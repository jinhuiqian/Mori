//! Run the seed on the older revision, then read the same isolated profile
//! with the candidate. Never consult the machine's configured profile path.
use super::*;

/// Account for the first-open checkpoint without hiding unexpected files.
/// Keep the non-recursive remove_dir assertions in the owning tests.
pub(in crate::workspace::desktop) fn remove_checkpoint(root: &Path, preferences: Option<&[u8]>) {
    let tmp = std::env::temp_dir();
    let relative = root.strip_prefix(&tmp).expect("expected a temporary profile");
    assert!(relative.to_string_lossy().starts_with("mori-"));
    let vault = root.join(".mori-upgrade");
    let build = env!("MORI_BUILD_NUMBER");
    let saved = vault.join(format!("saved-{build}"));
    let before = saved.join("before");
    assert!(super::super::migration::snapshot::plain(&before).unwrap());
    assert_eq!(fs::read_to_string(saved.join("build")).unwrap(), build);
    assert_eq!(
        fs::read_to_string(saved.join("format")).unwrap(),
        "mori-workspace-v1"
    );
    if let Some(original) = preferences {
        let prefs = before.join("preferences.json");
        assert_eq!(fs::read(&prefs).unwrap(), original);
        fs::remove_file(prefs).unwrap();
    }
    fs::remove_dir(before).unwrap();
    fs::remove_file(saved.join("build")).unwrap();
    fs::remove_file(saved.join("format")).unwrap();
    fs::remove_dir(saved).unwrap();
    fs::remove_dir(vault).unwrap();
}

fn fixture() -> PathBuf {
    let name = std::env::var("MORI_UPGRADE_FIXTURE").expect("choose a fresh fixture name");
    assert!(!name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric()));
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .unwrap()
        .join("artifacts/qa")
        .join(format!("profile-upgrade-{name}"));
    assert!(!dir.is_symlink());
    dir
}

#[test]
#[ignore = "isolated cross-version producer"]
fn seed_old_profile() {
    let root = fixture();
    fs::create_dir(&root).unwrap();
    let (mut profile, _) = Profile::open(root.clone()).unwrap();
    let draft = Draft {
        title: "升级前的待办".into(),
        day: draft::clock("").unwrap().0.iso(),
        minute: -1,
        ..Default::default()
    };
    profile.apply(Command::Add(draft, None)).unwrap();
    super::super::library::seed_upgrade_fixture(&root);
    link::seed_upgrade_fixture(&root);
    fs::write(root.join("themeMode"), "dark").unwrap();
    fs::create_dir_all(root.join("todo/files")).unwrap();
    fs::write(root.join("todo/files/sample.blob"), b"fixture payload").unwrap();
}

#[test]
#[ignore = "requires a separately seeded older profile"]
fn read_upgraded_profile() {
    let root = fixture();
    let build = env!("MORI_BUILD_NUMBER").parse::<u64>().unwrap() + 1;
    let (_, snapshot) = Profile::open_at(root.clone(), build).unwrap();
    assert_eq!(snapshot.items[0].text, "升级前的待办");
    assert!(matches!(snapshot.theme, Theme::Dark));
    assert!(snapshot.paired);
    link::verify_upgrade_fixture(&root);
    super::super::library::verify_upgrade_fixture(&root);
    assert_eq!(
        fs::read(root.join("todo/files/sample.blob")).unwrap(),
        b"fixture payload"
    );
    let backup = root.join(format!(".mori-upgrade/saved-{build}/before"));
    for path in [
        "todo/state.bin",
        "todo/files/sample.blob",
        "companion.bin",
        "themeMode",
        "clipboard-history.bin",
        "Favorites/favorites.json",
    ] {
        assert_eq!(
            fs::read(root.join(path)).unwrap(),
            fs::read(backup.join(path)).unwrap()
        );
    }
}
