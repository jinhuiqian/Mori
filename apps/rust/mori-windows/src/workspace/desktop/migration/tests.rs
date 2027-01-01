use super::*;
use std::collections::BTreeMap;
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("mori-import-case-{}", draft::id().unwrap()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
    fn source(&self) -> PathBuf {
        self.0.join("old")
    }
    fn dest(&self) -> PathBuf {
        self.0.join("new")
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn put(p: &Path, v: &Value) {
    write(p, &serde_json::to_vec(v).unwrap()).unwrap()
}
fn inventory(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    for e in fs::read_dir(root).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            out.extend(inventory(&p))
        } else {
            out.insert(p.clone(), fs::read(&p).unwrap());
        }
    }
    out
}
fn doc(root: &Path, name: &str) {
    let reg = |v: Value| json!({"value":v,"actor":0,"clock":1});
    let state = json!({"version":1,"labelCatalog":["办公"],"clock":1,"rows":[
        {"id":"task","kind":"item","deleted":false,"fields":{"content":reg(json!(name)),"title":reg(json!(name)),
          "created":reg(json!(1700000000000i64)),"type":reg(json!("task")),"done":reg(json!(false))}}
    ]});
    sealed(&root.join("todo/state.bin"), &state).unwrap();
}
#[test]
fn imports_old_phone_roots_receipts_and_encrypted_settings_without_writing_source() {
    let t = Temp::new();
    let (old, new) = (t.source(), t.dest());
    let first = "1".repeat(32);
    let archived = "2".repeat(32);
    let a = old.join("devices").join(&first);
    let b = old.join("devices").join(&archived);
    let (pfx, _) = link::legacy::fixture();
    write(&old.join("identity.bin"), &pfx).unwrap();
    let token = "A".repeat(64);
    write(
        &old.join("pairing.bin"),
        &store::protect(&mut token.as_bytes().to_vec(), true).unwrap(),
    )
    .unwrap();
    sealed(
        &old.join("devices.bin"),
        &json!({
            "Selected":first,"Phones":[
                {"Id":"legacy","Legacy":true,"Name":"旧手机","Token":token},
                {"Id":first,"Name":"办公手机","Token":"F".repeat(64),"PhoneIdentity":"3".repeat(64)}
            ],"Archived":[{"Id":archived,"PhoneIdentity":"4".repeat(64)}]
        }),
    )
    .unwrap();
    doc(&old, "旧手机资料");
    doc(&old.join("local"), "本机资料");
    doc(&a, "办公资料");
    doc(&b, "已移除资料");
    put(
        &old.join("preferences.json"),
        &json!({"CloseToTray":false,"ThemeMode":"dark","SelectionTranslateEnabled":false,
        "CaptureHotkey":{"Key":115,"Modifiers":0}}),
    );
    put(
        &old.join("launcher.json"),
        &json!({"Shortcut":"altSpace","Pinned":["command:todo"]}),
    );
    fs::write(old.join("island-background.bin"), b"MBG\x02\x02").unwrap();
    fs::write(old.join("island-lyrics.bin"), [1]).unwrap();
    fs::write(old.join("island-lyrics-position.bin"), [0; 72]).unwrap();
    let clipboard = "测试内容";
    let hash = store::digest(clipboard.as_bytes()).unwrap();
    sealed(&a.join("clipboard-history.bin"),&json!({"vector":[1,0],"epoch":[0,0],"policy":[1,0],"sensitivePolicy":[0,0],"recording":true,
        "sensitive":false,"rows":[{"text":clipboard,"id":hash,"dots":[1,0],"at":1700000000000i64,"source":0,"secret":false}]})).unwrap();
    sealed(
        &a.join("clipboard-pins.bin"),
        &json!([{"Id":hash,"Text":clipboard,"At":1700000000000i64,"Source":0}]),
    )
    .unwrap();
    let src = b"example";
    let sum = store::digest(src).unwrap().to_ascii_uppercase();
    let id = "9".repeat(32);
    put(
        &old.join("收藏夹/favorites.json"),
        &json!({"version":2,"categories":[],"items":[
            {"kind":"file","id":id,"fileMode":"managed","fileName":"说明.txt","title":"说明","content":"","tags":[],"sensitive":false},
            {"kind":"text","id":"protected","title":"隐私","content":"fixture-private-note","tags":[],"sensitive":true}
        ]}),
    );
    write(&old.join("收藏夹/files").join(&id).join("说明.txt"), src).unwrap();
    let receipt = old.join("Received");
    write(&receipt.join("收到.txt"), src).unwrap();
    put(
        &a.join(format!("file-inbox/{id}.json")),
        &json!({"Id":id,"Name":"收到.txt","Target":"收到.txt",
        "Directory":receipt,"Phase":"saved","Size":src.len(),"Sha256":sum,"Updated":"2026-12-10T02:00:00Z"}),
    );
    let sent = "7".repeat(32);
    let out = a.join("file-outbox/saved-originals");
    put(
        &out.join(format!("{sent}.json")),
        &json!({"Id":sent,"Name":"报告.txt","Size":src.len(),"Hash":sum,
        "Status":"已送达","Created":"2026-12-10T02:00:00Z"}),
    );
    write(&out.join(&sent).join("报告.txt"), src).unwrap();
    // Exercise persisted screenshot metadata and the clipboard-compatible
    // digest through the production history writer, inside this fixture.
    let shot = history::request(
        &old,
        history::Request(1, history::Op::Pixels(8, 8, vec![220; 256])),
    );
    assert!(shot.1.is_ok());
    write(&old.join("Stash/work/memo.txt"), src).unwrap();
    write(&old.join("Stash/work/folder/sheet.txt"), src).unwrap();
    put(
        &old.join("drop-shelf.json"),
        &json!({"version":2,"activeColumnId":"work","columns":[
            {"id":"work","name":"办公","items":[{"id":"note","path":old.join("Stash/work/memo.txt"),"managed":true,"sha":sum},{"id":"folder","managed":true,"path":old.join("Stash/work/folder")}]}
        ]}),
    );
    let before = inventory(&old);
    prepare_into(&old, &new, "fixture").unwrap();
    assert_eq!(fs::read(new.join("shelf-files/memo.txt")).unwrap(), src);
    assert_eq!(fs::read(new.join("island-lyrics.bin")).unwrap(), [1]);
    assert_eq!(
        fs::read(new.join("island-lyrics-position.bin")).unwrap(),
        [0; 72]
    );
    let shelf: Value =
        serde_json::from_slice(&fs::read(new.join("drop-shelf.json")).unwrap()).unwrap();
    assert_eq!(
        shelf["columns"][0]["items"][0]["path"],
        json!(new.join("shelf-files").join("memo.txt"))
    );
    history::validate_import(&new.join("screenshots")).unwrap();
    assert_eq!(
        fs::read(new.join("shelf-files/folder/sheet.txt")).unwrap(),
        src
    );
    assert_eq!(inventory(&old), before);
    let book = devices::Book::read(&new).unwrap();
    assert_eq!(book.current, first);
    assert_eq!(book.devices.len(), 3);
    assert!(!book.active(&archived));
    let active = new.join("phones").join(&first);
    assert!(new
        .join("phones")
        .join(LEGACY)
        .join("companion.bin")
        .is_file());
    assert!(!new
        .join("phones")
        .join(&archived)
        .join("companion.bin")
        .exists());
    assert!(!new.join("companion.bin").exists());
    assert_eq!(
        fs::read(active.join("clipboard-history.bin")).unwrap(),
        fs::read(a.join("clipboard-history.bin")).unwrap()
    );
    assert_eq!(
        fs::read(active.join("transfers/Received/收到.txt")).unwrap(),
        src
    );
    assert_eq!(
        fs::read(active.join("transfers/Sent").join(sent).join("报告.txt")).unwrap(),
        src
    );
    assert_eq!(
        fs::read(new.join("Favorites/files").join(&id).join("说明.txt")).unwrap(),
        src
    );
    let favorites = fs::read_to_string(new.join("Favorites/favorites.json")).unwrap();
    assert!(favorites.contains("protectedBody") && !favorites.contains("fixture-private-note"));
    assert!(new.join("launcher.bin").is_file());
    assert_eq!(mori_island::panel::BackgroundSetting::read(&new).kind, 2);
    assert!(!new.join("launcher.json").exists());
    let (profile, snapshot) = store::Profile::open(new.clone()).unwrap();
    assert_eq!(snapshot.items[0].text, "办公资料");
    assert_eq!(snapshot.transfers.shelf_base, new);
    assert!(snapshot.paired);
    assert!(!snapshot.run.tray && !snapshot.run.input.selection);
    assert_eq!(snapshot.run.screen.0[0], (115, 0));
    assert_eq!(snapshot.run.input.shortcut, settings::Shortcut::AltSpace);
    drop(profile);
    let saved = inventory(&new);
    prepare_into(&old, &new, "fixture").unwrap();
    assert_eq!(inventory(&new), saved);
    assert_eq!(inventory(&old), before);
}
#[test]
fn failed_migrations_never_overwrite_either_workspace() {
    let t = Temp::new();
    let (old, new) = (t.source(), t.dest());
    write(&old.join("todo/state.bin"), b"broken").unwrap();
    let before = inventory(&old);
    assert!(prepare_into(&old, &new, "fixture").is_err());
    assert!(!new.exists());
    assert_eq!(inventory(&old), before);
    assert_eq!(fs::read_dir(&t.0).unwrap().count(), 1);
    write(&new.join("sentinel"), b"previous").unwrap();
    assert!(prepare_into(&old, &new, "fixture").is_err());
    assert_eq!(fs::read(new.join("sentinel")).unwrap(), b"previous");
    let mut view = Snapshot::new(&old);
    assert!(view.read(Path::new("../new/sentinel"), 128).is_err());
    view.watch(&old.join("todo/state.bin")).unwrap();
    fs::write(old.join("todo/state.bin"), b"updated test fixture").unwrap();
    assert!(view.unchanged().is_err());
}
#[test]
fn moving_portable_install_only_reuses_a_unique_verified_import() {
    let t = Temp::new();
    let old = t.source();
    doc(&old.join("MoriData"), "上次导入的工作区");
    let path = select(&t.0, &old, true).unwrap();
    assert_eq!(select(&t.0, &t.dest(), false).unwrap(), path);
    let other = t.0.join("other");
    doc(&other.join("MoriData"), "另一份");
    let second = select(&t.0, &other, true).unwrap();
    assert_ne!(path, second);
    assert!(select(&t.0, &t.dest(), false).is_err());
    assert_eq!(select(&t.0, &other, false).unwrap(), second);
}

#[test]
fn ordinary_start_does_not_import_and_legacy_state_cannot_replace_native_data() {
    let t = Temp::new();
    let native = t.0.join("Mori.Native");
    doc(&native, "已存在的独立工作区");
    let old = t.0.join("MoriData");
    doc(&old, "旧待办");
    let retained = inventory(&native);
    let before = inventory(&old);
    assert_eq!(select(&t.0, &t.0, false).unwrap(), native);
    let dest = select(&t.0, &t.0, true).unwrap();
    assert_ne!(dest, native);
    assert_eq!(select(&t.0, &t.0, false).unwrap(), dest);
    let (_profile, snap) = store::Profile::open(dest).unwrap();
    assert_eq!(snap.items[0].text, "旧待办");
    assert!(!snap.paired);
    assert_eq!(retained, inventory(&native));
    assert_eq!(before, inventory(&old));
}
#[test]
fn standalone_favorites_and_receipt_only_files_are_isolated() {
    let t = Temp::new();
    let old = t.source();
    let dest = t.dest();
    let favorites = t.0.join("MoriFavoritesLegacy/Favorites/favorites.json");
    put(
        &favorites,
        &json!({"version":1,"categories":[],"items":[
            {"id":"test","title":"单独保存","content":"备忘","kind":"text","sensitive":false,"tags":[]}
        ]}),
    );
    let receipt = old.join("Received").join("记录.txt");
    write(&receipt, b"copy").unwrap();
    let other = old.join("Received").join("not-recorded.txt");
    write(&other, b"unrelated").unwrap();
    put(
        &old.join("received-times.json"),
        &json!({(receipt.to_str().unwrap()):1700000000000i64}),
    );
    let original = inventory(&old);
    prepare_into(&old, &dest, "fixture").unwrap();
    assert_eq!(
        fs::read(dest.join("transfers/Received/记录.txt")).unwrap(),
        b"copy"
    );
    assert!(!dest.join("transfers/Received/not-recorded.txt").exists());
    assert!(fs::read_to_string(dest.join("Favorites/favorites.json"))
        .unwrap()
        .contains("单独保存"));
    assert_eq!(inventory(&old), original);
}
#[test]
fn removed_legacy_tokens_are_not_revived_in_local_mode() {
    let t = Temp::new();
    let old = t.source();
    let id = "6".repeat(32);
    write(
        &old.join("pairing.bin"),
        &store::protect(&mut "A".repeat(64).into_bytes(), true).unwrap(),
    )
    .unwrap();
    sealed(
        &old.join("devices.bin"),
        &json!({"Selected":id,"LocalOnly":true,"Phones":[
        {"Id":id,"Name":"手机","Token":"B".repeat(64)}]}),
    )
    .unwrap();
    doc(&old, "被移除的旧手机");
    let plan = registry::plan(&mut Snapshot::new(&old)).unwrap();
    assert!(plan.book.current.is_empty());
    assert!(!plan.book.active(LEGACY));
    assert_eq!(plan.scopes.iter().filter(|s| s.token.is_some()).count(), 1);
    assert!(plan
        .scopes
        .iter()
        .find(|s| s.to == Path::new("phones").join(LEGACY))
        .unwrap()
        .token
        .is_none());
}
#[test]
fn duplicate_tokens_and_untrusted_device_paths_fail_closed() {
    for candidate in ["../escape", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"] {
        let t = Temp::new();
        let old = t.source();
        sealed(
            &old.join("devices.bin"),
            &json!({"Selected":"legacy","Phones":[
            {"Id":"legacy","Name":"旧版","Token":"a".repeat(64),"Legacy":true},
            {"Id":candidate,"Name":"另一台","Token":"a".repeat(64)}]}),
        )
        .unwrap();
        assert!(registry::plan(&mut Snapshot::new(&old)).is_err());
    }
}
