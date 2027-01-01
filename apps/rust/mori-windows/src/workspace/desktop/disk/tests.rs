use super::*;
use std::{
    fs,
    time::{Duration, SystemTime},
};
impl Disk {
    pub fn fixture_large_files(&mut self) {
        self.running = None;
        self.view = View::Large;
        self.tree = Some(Arc::new(Index::fixture_scanning_drive()));
        self.clear_rows();
        self.tiles.filter = "合".into();
    }
    pub fn fixture_drive(&mut self) {
        let drive = Index::fixture_scanning_drive().volume;
        self.drives = vec![drive.clone()];
        self.select(drive);
    }
    pub fn fixture_map_in_progress(&mut self) {
        self.running = None;
        self.view = View::Map;
        self.tree = None;
        self.clear_rows();
        let index = Index::fixture_scanning_drive();
        self.volume = Some(index.volume.clone());
        self.preview_map = Some((index, tiles::Map::default()));
        self.running = Some(Running {
            task: Task::Scan,
            work: Work::new(0),
            rx: mpsc::channel().1,
        });
        self.running.as_ref().unwrap().work.progress(12_846, 0);
        self.message.clear();
    }
}
#[test]
fn large_kind_filter_relative_age_and_session_cache_work() {
    let base = std::env::temp_dir().join(format!("mori-disk-opt-{}", draft::id().unwrap()));
    fs::create_dir_all(&base).unwrap();
    let clip = base.join("demo.mp4");
    let setup = base.join("installer.msi");
    let archive = base.join("backup.zip");
    fs::write(&clip, vec![1u8; 64 * 1024]).unwrap();
    fs::write(&setup, vec![2u8; 128 * 1024]).unwrap();
    fs::write(&archive, vec![3u8; 96 * 1024]).unwrap();
    let old_time = SystemTime::now() - Duration::from_secs(120 * 86400);
    fs::OpenOptions::new().write(true).open(&archive).unwrap().set_modified(old_time).unwrap();
    let vol = Volume::read(base.clone()).unwrap();
    let job = Work::new(0);
    let tree = scan::scan(vol.clone(), &job).unwrap();
    assert_eq!(lenses::analyze(&tree, "", 0, false, &job).unwrap().len(), 3);
    let videos = lenses::analyze(&tree, "", 1, false, &job).unwrap();
    assert_eq!(videos.len(), 1);
    assert_eq!(tree.label(videos[0].node), "demo.mp4");
    let installers = lenses::analyze(&tree, "", 2, false, &job).unwrap();
    assert_eq!(installers.len(), 1);
    assert_eq!(tree.label(installers[0].node), "installer.msi");
    let archives = lenses::analyze(&tree, "", 3, false, &job).unwrap();
    assert_eq!(archives.len(), 1);
    assert_eq!(tree.label(archives[0].node), "backup.zip");
    let old_only = lenses::analyze(&tree, "", 0, true, &job).unwrap();
    assert_eq!(old_only.len(), 1);
    assert_eq!(tree.label(old_only[0].node), "backup.zip");
    let now = 1_700_000_000_000i64;
    assert_eq!(view::relative_age(now, now).as_deref(), Some("今天"));
    assert_eq!(view::relative_age(now - 5 * scan::DAY, now).as_deref(), Some("5 天前"));
    assert_eq!(view::relative_age(now - 95 * scan::DAY, now).as_deref(), Some("3 个月前"));
    assert_eq!(view::relative_age(now - 400 * scan::DAY, now).as_deref(), Some("1 年前"));

    let mut disk = Disk {
        volume: Some(vol.clone()),
        tree: Some(Arc::new(tree)),
        ..Default::default()
    };
    let other = Volume {
        path: PathBuf::from(r"Z:\other"),
        display: "其他".into(),
        capacity: 100 * MIB,
        free: 50 * MIB,
        serial: 99,
        fast: false,
    };
    disk.select(other);
    assert!(disk.tree.is_none());
    disk.select(vol);
    assert!(disk.tree.is_some());
    disk.leave();
    assert!(disk.cached.is_empty());

    for f in [clip, setup, archive] {
        fs::remove_file(f).unwrap();
    }
    fs::remove_dir(base).unwrap();
}
#[test]
fn scan_duplicate_verification_and_stale_replies() {
    let base = std::env::temp_dir().join(format!("mori-analysis-{}", draft::id().unwrap()));
    let area = base.join("fixtures");
    fs::create_dir_all(&area).unwrap();
    let bytes = vec![23u8; 128 * 1024];
    let a = area.join("会议记录.txt");
    let b = area.join("copy.txt");
    let c = area.join("third.txt");
    fs::write(&a, &bytes).unwrap();
    fs::write(&b, &bytes).unwrap();
    fs::write(&c, vec![55u8; bytes.len()]).unwrap();
    let link = area.join("duplicate-link.txt");
    fs::hard_link(&c, &link).unwrap();
    let temp = area.join("previous.msi");
    fs::write(&temp, vec![13u8; 2 << 20]).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&temp)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(10 * 86400))
        .unwrap();
    let protected = area.join(".ssh");
    fs::create_dir(&protected).unwrap();
    let volume = Volume::read(area.clone()).unwrap();
    let work = Work::new(0);
    let tree = scan::scan(volume.clone(), &work).unwrap();
    let p = Policy::load(&base.join("empty-profile")).unwrap();
    assert!(p.blocked(&protected.join("id.tmp")));
    assert_eq!(tree.nodes.len(), 7);
    for path in [&c, &link] {
        let index = tree.nodes[0]
            .children()
            .find(|&i| tree.path(i) == *path)
            .unwrap();
        assert!(tree.file(index).blocked);
    }
    assert_eq!(tree.missed, 0);
    assert_eq!(tree.nodes[0].used, 3 * 128 * 1024 + 2 * MIB);
    let snapshot = tree.fixture_overview();
    assert_eq!(snapshot.nodes[0].used, tree.nodes[0].used);
    assert!(snapshot.nodes.iter().all(|n| !n.complete()));
    assert!(snapshot
        .nodes
        .iter()
        .skip(1)
        .all(|n| n.children().is_empty()));
    assert_eq!(
        snapshot.nodes.iter().skip(1).map(|n| n.used).sum::<u64>(),
        tree.nodes[0].used
    );
    let mut reading = Disk {
        view: View::Map,
        ..Default::default()
    };
    let (tx, rx) = mpsc::channel();
    let scan_job = Work::new(0);
    *scan_job.overview.lock().unwrap() = Some(snapshot);
    reading.running = Some(Running {
        task: Task::Scan,
        work: scan_job.clone(),
        rx,
    });
    assert!(!reading.receive(scan_job.id + 1));
    assert!(reading.preview_map.is_none());
    assert!(!reading.receive(scan_job.id));
    assert!(reading.preview_map.is_some() && !reading.at_map() && reading.tree.is_none());
    tx.send(Err("已中止")).ok().unwrap();
    assert!(reading.receive(scan_job.id));
    assert!(reading.preview_map.is_none() && reading.tree.is_none());
    let found = policy::duplicates(&tree, &p, &work, 65536).unwrap();
    assert_eq!(found.len(), 2);
    let id = found[1].node;
    let target = Target::new(&tree, id, Some(tree.file(found[1].other.unwrap())));
    policy::verify(&target, &p, &work).unwrap();
    fs::write(&target.file.path, b"newer").unwrap();
    assert!(policy::verify(&target, &p, &work).is_err());
    assert!(FileRef::from_path(link.clone(), false)
        .unwrap()
        .check()
        .is_err());
    let mut stopped = Disk::default();
    stopped.select(volume);
    stopped.start(Task::Scan, |_| Ok(Output::Rows(Vec::new())));
    let ticket = stopped.running.as_ref().unwrap().work.id;
    stopped.leave();
    assert!(!stopped.receive(ticket));
    for file in [a, b, c, link, temp] {
        fs::remove_file(file).unwrap()
    }
    for dir in [protected, area, base] {
        fs::remove_dir(dir).unwrap()
    }
}
#[test]
fn lenses_preserve_an_original_and_review_directory_contents() {
    use std::io::{Seek, SeekFrom, Write};
    let root = std::env::temp_dir().join(format!("mori-lens-{}", draft::id().unwrap()));
    fs::create_dir(&root).unwrap();
    let shorter = root.join("原件");
    let other = root.join("其他目录");
    let gradle = root.join(".gradle");
    let cache = gradle.join("caches");
    for p in [&shorter, &other, &gradle, &cache] {
        fs::create_dir(p).unwrap();
    }
    let retained = shorter.join("原文件.dat");
    let backup = other.join("相同的副本.dat");
    let distinct = other.join("同样大小的另一个文件.dat");
    let content = vec![0x43; 512 * 1024];
    for f in [&retained, &backup, &distinct] {
        fs::write(f, &content).unwrap();
    }
    // The first, middle and last sample match, the full contents do not.
    let mut d = fs::OpenOptions::new().write(true).open(&distinct).unwrap();
    d.seek(SeekFrom::Start(104000)).unwrap();
    d.write_all(&[5]).unwrap();
    drop(d);
    let dep = cache.join("dependency.bin");
    fs::File::create(&dep).unwrap().set_len(21 * MIB).unwrap();
    let policy = Policy::load(&root.join("profile")).unwrap();
    let job = Work::new(0);
    let tree = scan::scan(Volume::read(root.clone()).unwrap(), &job).unwrap();
    let matches = policy::duplicates(&tree, &policy, &job, 65536).unwrap();
    assert_eq!(matches.len(), 2);
    let first = matches[0].other.unwrap();
    assert_eq!(tree.path(first), retained);
    let id = tree.resolve(&cache).unwrap();
    let disk = Disk {
        view: View::Duplicates,
        policy: Some(Arc::new(policy)),
        tree: Some(Arc::new(tree)),
        rows: matches,
        ..Default::default()
    };
    let target = disk.candidate(&disk.rows[1]).unwrap();
    assert_eq!(target.file.path, backup);
    let tree = disk.tree.clone().unwrap();
    assert!(!disk.removable(tree.resolve(&gradle).unwrap()));
    let dir = tree.file(id);
    assert!(
        dir.current(),
        "directory stamp {:?} != {:?}",
        dir.stamp,
        FileRef::from_path(dir.path.clone(), false).map(|f| f.stamp)
    );
    let child = tree.file(tree.resolve(&dep).unwrap());
    child.check().unwrap();
    policy::verify_tree(&tree, id, disk.policy.as_ref().unwrap(), &job).unwrap();
    fs::write(&retained, "new version").unwrap();
    assert!(policy::verify(&target, disk.policy.as_ref().unwrap(), &job).is_err());
    for file in [retained, backup, distinct, dep] {
        fs::remove_file(file).unwrap();
    }
    for p in [cache, gradle, other, shorter, root] {
        fs::remove_dir(p).unwrap();
    }
}

#[test]
fn receipt_reconciles_only_confirmed_nodes_and_keeps_the_real_free_space() {
    let mut tree = Index::fixture_scanning_drive();
    tree.limited = false;
    tree.volume.serial = 17;
    let mut drive = tree.volume.clone();
    let before = tree.nodes[0].used;
    let removed = tree.nodes[1].used;
    let kept = tree.nodes[2].used;
    let mut disk = Disk {
        volume: Some(drive.clone()),
        tree: Some(Arc::new(tree)),
        ..Default::default()
    };
    disk.tiles.selected = Some(1);
    let stale = disk.tiles.revision;
    drive.free += 1024;
    disk.reconcile(policy::Receipt {
        removed: vec![1], skipped: 1, volume: Some(drive.clone()),
    });
    let remaining = disk.tree.as_ref().unwrap();
    assert!(remaining.nodes[1].removed() && !remaining.nodes[2].removed());
    assert_eq!(remaining.nodes[2].used, kept);
    assert_eq!(remaining.nodes[0].used, before - removed);
    assert_eq!(disk.freed_bytes, removed);
    assert_eq!(remaining.volume.free, drive.free);
    assert!(disk.at_map() && disk.tiles.selected.is_none());
    assert!(disk.message.contains("跳过 1 项"));
    assert_eq!(disk.tiles.hovered(Some(Action::Disk(Button::Tile(stale, 1)))), None);
    for hit in [Button::Rank(disk.tiles.revision, 2), Button::Tile(disk.tiles.revision, 2)] {
        assert_eq!(disk.tiles.hovered(Some(Action::Disk(hit))), Some(2));
    }
}
