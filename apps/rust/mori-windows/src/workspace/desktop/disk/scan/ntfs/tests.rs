//! Synthetic FILE_LAYOUT_ENTRY pages. Tests never start an elevated
//! process, enumerate a user volume, or use a physical volume handle.
use super::*;

fn put(v: &mut [u8], at: usize, n: u32) {
    v[at..at + 4].copy_from_slice(&n.to_le_bytes());
}
fn number(v: &mut [u8], at: usize, n: u64) {
    v[at..at + 8].copy_from_slice(&n.to_le_bytes());
}
fn text(v: &mut Vec<u8>, s: &str) {
    for u in s.encode_utf16() {
        v.extend_from_slice(&u.to_le_bytes())
    }
    while v.len() % 8 != 0 {
        v.push(0)
    }
}
fn page(records: &[Vec<u8>]) -> Vec<u8> {
    let mut data = vec![0; 16];
    put(&mut data, 0, records.len() as u32);
    put(&mut data, 4, 16);
    for (i, r) in records.iter().enumerate() {
        let start = data.len();
        data.extend_from_slice(r);
        if i + 1 < records.len() {
            put(&mut data, start + 4, r.len() as u32);
        }
    }
    data
}
fn record(id: u64, names: &[(u64, &str, u32)], attr: u32, streams: &[(&str, u64, u64)]) -> Vec<u8> {
    let mut data = vec![0; 112];
    put(&mut data, 0, 1);
    put(&mut data, 12, attr);
    number(&mut data, 16, id);
    put(&mut data, 32, 48);
    number(&mut data, 48, 123456);
    number(&mut data, 64, 654321);
    let mut prev = None;
    for (parent, name, flags) in names {
        let at = data.len();
        if let Some(p) = prev {
            put(&mut data, p, (at - p) as u32);
        } else {
            put(&mut data, 24, at as u32);
        }
        prev = Some(at);
        data.resize(at + 24, 0);
        put(&mut data, at + 4, *flags);
        number(&mut data, at + 8, *parent);
        put(&mut data, at + 16, (name.encode_utf16().count() * 2) as u32);
        text(&mut data, name);
    }
    prev = None;
    for (name, size, used) in streams {
        let at = data.len();
        if let Some(p) = prev {
            put(&mut data, p + 4, (at - p) as u32);
        } else {
            put(&mut data, 28, at as u32);
        }
        prev = Some(at);
        data.resize(at + 48, 0);
        put(&mut data, at, 2);
        number(&mut data, at + 16, *used);
        number(&mut data, at + 24, *size);
        put(&mut data, at + 36, 0x80);
        put(&mut data, at + 44, (name.encode_utf16().count() * 2) as u32);
        text(&mut data, name);
    }
    data
}
fn index() -> Index {
    let root = Node {
        parent: 0,
        offset: 0,
        length: 3,
        flags: DIR,
        first: 0,
        count: 0,
        branch: 0,
        size: 0,
        used: 0,
        number: 5,
        modified: 0,
        created: 0,
    };
    Index {
        volume: Volume {
            path: r"Q:\".into(),
            display: String::new(),
            capacity: 100000,
            free: 30000,
            serial: 42,
            fast: true,
        },
        nodes: vec![root],
        names: r"Q:\".encode_utf16().collect(),
        additions: Default::default(),
        missed: 0,
        limited: false,
        stopped: false,
    }
}
fn wire(pages: &[Vec<u8>]) -> Vec<u8> {
    let mut v = vec![];
    for p in pages {
        v.extend_from_slice(&(p.len() as u32).to_le_bytes());
        v.extend_from_slice(p);
    }
    v.extend_from_slice(&0u32.to_le_bytes());
    v
}
#[test]
fn reordered_directories_links_streams_and_preview_account_for_space_once() {
    let first = page(&[
        record(
            110,
            &[(33, "财务📋.docx", 1), (33, "DOCUMENT.DOC", 2)],
            0,
            &[("::$DATA", 2000, 4096), (":notes:$DATA", 30, 1024)],
        ),
        record(
            90,
            &[(30, "一.jpg", 1), (31, "另一个名称.jpg", 0)],
            0,
            &[("", 3000, 4096)],
        ),
        record(91, &[(5, "根目录.txt", 3)], 0, &[("", 38, 0)]),
        record(33, &[(30, "子目录", 1)], FILE_ATTRIBUTE_DIRECTORY, &[]),
    ]);
    let second = page(&[
        record(30, &[(5, "工作", 1)], FILE_ATTRIBUTE_DIRECTORY, &[]),
        record(31, &[(5, "备份", 1)], FILE_ATTRIBUTE_DIRECTORY, &[]),
    ]);
    let job = Work::new(0);
    let mut layout = Layout::new(index());
    layout.page(&first, &job).unwrap();
    assert!(layout.preview().is_none());
    layout.page(&second, &job).unwrap();
    let frame = layout.preview().unwrap();
    assert!(frame.nodes.iter().all(|n| !n.complete()));
    assert_eq!(frame.nodes[0].used, 9216);
    let v = consume(wire(&[first, second]).as_slice(), index(), &job).unwrap();
    assert_eq!((v.nodes.len(), v.nodes[0].used, v.missed), (8, 9216, 0));
    assert_eq!(v.nodes[0].children(), 1..4);
    let item = v.resolve(Path::new(r"Q:\工作\子目录\财务📋.docx")).unwrap();
    let f = v.file(item);
    assert_eq!(
        f.stamp,
        Stamp {
            number: 110,
            size: 2000,
            modified: 654321,
            created: 123456
        }
    );
    assert_eq!(v.nodes[item].used, 5120);
    assert!(!f.blocked);
    for name in [r"Q:\工作\一.jpg", r"Q:\备份\另一个名称.jpg"] {
        assert!(v.file(v.resolve(Path::new(name)).unwrap()).blocked);
    }
    assert!(v
        .resolve(Path::new(r"Q:\工作\子目录\DOCUMENT.DOC"))
        .is_none());
}
#[test]
fn disconnected_subtrees_and_reparse_points_cannot_be_actionable() {
    let data = page(&[
        record(
            30,
            &[(5, "目录链接", 1)],
            FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT,
            &[],
        ),
        record(31, &[(30, "不可见", 1)], 0, &[("", 100, 100)]),
        record(32, &[(33, "循环", 1)], FILE_ATTRIBUTE_DIRECTORY, &[]),
        record(33, &[(32, "循环", 1)], FILE_ATTRIBUTE_DIRECTORY, &[]),
        record(
            34,
            &[(5, "压缩", 1)],
            FILE_ATTRIBUTE_COMPRESSED,
            &[("", 25000, 64)],
        ),
        record(35, &[(220, "未出现的父目录", 1)], 0, &[("", 2000, 3000)]),
    ]);
    let data = consume(wire(&[data]).as_slice(), index(), &Work::new(0)).unwrap();
    assert_eq!((data.nodes.len(), data.nodes[0].used), (3, 64));
    assert!(data.missed >= 4 && !data.nodes[0].complete());
    assert!(data.file(1).blocked && data.file(2).blocked);
}
#[test]
fn malformed_pages_cancel_and_folder_selection_do_not_start_a_reader() {
    let job = Work::new(0);
    for path in [r"C:", r"C:\Temp", r"\\server\share", r"\\?\C:\", r"..\"] {
        assert_eq!(drive_letter(Path::new(path)), None);
    }
    assert_eq!(drive_letter(Path::new(r"c:\")), Some(b'C'));
    let valid = page(&[record(42, &[(5, "测试", 1)], 0, &[("", 1024, 4096)])]);
    let mut malformed = vec![];
    for (offset, tag) in [
        (4, 0),
        (16 + 24, 8),
        (16 + 4, 32),
        (16 + 112 + 16, 17),
        (16 + 28, 99999),
    ] {
        let mut corrupt = valid.clone();
        put(&mut corrupt, offset, tag);
        malformed.push(corrupt);
    }
    for name in [
        ".",
        "..",
        "C:other",
        r"item\file",
        "file.",
        "\0",
        "bad/leaf",
    ] {
        malformed.push(page(&[record(22, &[(5, name, 1)], 0, &[("", 1, 1)])]));
    }
    malformed.push(page(&[record(
        34,
        &[(5, "two", 0)],
        0,
        &[("", 1, 1), ("::$DATA", 1, 1)],
    )]));
    for sample in malformed {
        assert!(consume(wire(&[sample]).as_slice(), index(), &job).is_err());
    }
    assert!(consume(&(PAGE as u32 + 1).to_le_bytes()[..], index(), &job).is_err());
    let mut partial = wire(&[valid]);
    partial.truncate(partial.len() - 2);
    assert!(consume(partial.as_slice(), index(), &job).is_err());
    job.stop();
    assert_eq!(consume(&[][..], index(), &job).err(), Some(CANCEL));
}

#[test]
#[ignore = "one-off boundary check, reserves 192 MiB of synthetic names"]
fn reads_and_counts_the_last_file_beyond_the_old_scan_limit() {
    let mut tree = index();
    let root = tree.nodes[0].number;
    // Cross the former byte cap without scanning a real drive or creating
    // millions of temporary files. The normal record path must still work.
    tree.names.resize(192 * 1024 * 1024 / 2, 0);
    let end = page(&[record(300, &[(root, "最后一项.dat", 1)], 0, &[("", 17, 4096)])]);
    let full = consume(wire(&[end]).as_slice(), tree, &Work::new(0)).unwrap();
    assert!(!full.limited && !full.stopped);
    assert_eq!(full.label(1), "最后一项.dat");
    assert_eq!(full.nodes[0].used, 4096);
}
