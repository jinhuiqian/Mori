//! Session-only handoff for "save a copy, then upload it". Do not add
//! anything to Windows' global Recent list or watch the destination tree.
use super::*;
use std::sync::{atomic::AtomicUsize, Mutex, Weak};

const KEEP: i64 = 15 * 60 * 1000;
const SOURCE: &str = "Mori 另存";

#[derive(Default)]
pub(crate) struct Saved {
    records: Mutex<Vec<Record>>,
    revision: AtomicUsize,
}
#[derive(Clone)]
struct Record {
    path: PathBuf,
    stamp: (u64, u64, u64),
    at: i64,
}
impl Saved {
    pub(crate) fn generation(&self) -> usize {
        self.revision.load(Ordering::Acquire)
    }
    // The worker can finish after a lock or workspace switch. It cannot
    // publish into the new session, even when the same peer returns.
    pub(crate) fn report(session: &Weak<Self>, path: &Path) {
        let Some(live) = session.upgrade() else {
            return;
        };
        if !accepted(path, true) || !local(path) || !shelf::valid(path) {
            return;
        }
        let Some(stamp) = metadata(path, false) else {
            return;
        };
        let Ok(mut records) = live.records.lock() else {
            return;
        };
        let at = planner::now();
        records.retain(|r| {
            (0..KEEP).contains(&(at - r.at))
                && !r.path.as_os_str().eq_ignore_ascii_case(path.as_os_str())
        });
        records.truncate(7);
        records.insert(
            0,
            Record {
                path: path.to_owned(),
                stamp,
                at,
            },
        );
        live.revision.fetch_add(1, Ordering::Release);
    }
    pub(super) fn include(&self, items: &mut Recent, call: &Call) {
        let (records, now) = {
            let Ok(mut records) = self.records.lock() else {
                return;
            };
            // Take the timestamp after acquiring the lock so a save
            // arriving concurrently cannot be mistaken for a future entry.
            let now = planner::now();
            records.retain(|r| (0..KEEP).contains(&(now - r.at)));
            (records.clone(), now)
        };
        items
            .items
            .retain(|e| e.source != SOURCE || (0..KEEP).contains(&(now - e.at)));
        for entry in records {
            if !call.live() {
                break;
            }
            if !local(&entry.path)
                || !shelf::valid(&entry.path)
                || metadata(&entry.path, false) != Some(entry.stamp)
            {
                continue;
            }
            items.add_known(entry.path, SOURCE, false, entry.at, entry.stamp, now - KEEP);
        }
    }
}

#[test]
fn only_verified_exports_reach_the_next_open_or_save_in_this_workspace() {
    use super::super::super::super::documents::SaveTarget;
    let root = std::env::temp_dir().join(format!("mori-save-handoff-{}", draft::id().unwrap()));
    let custom = root.join("客户 2027");
    fs::create_dir_all(&custom).unwrap();
    let file = custom.join("报告.pdf");
    let active = Arc::new(Saved::default());
    let mut call = Call::new(String::new(), 44, Arc::new(AtomicBool::new(true)), false);
    call.saved = Some(active.clone());
    call.args = json!({"dialogMode":"open"});
    let make = |p: &Path| SaveTarget::from_dialog(p.to_owned(), None).offer_to(&active);
    let original = make(&file);
    assert!(original.write(b"partial", || false).is_err());
    assert_eq!(active.generation(), 0);
    original.write(b"success", || true).unwrap();
    make(&custom.join("private.json"))
        .write(b"{}", || true)
        .unwrap();
    assert_eq!(active.generation(), 1);
    let items = call.gather(&root, vec![]).unwrap();
    let key = items.items[0].key.clone();
    assert_eq!(items.items.len(), 1);
    assert_eq!(items.resolve(&key, true).unwrap(), file);
    assert!(!items
        .view(None)
        .unwrap()
        .to_string()
        .contains("mori-save-handoff-"));
    call.args = json!({"dialogMode":"save"});
    let dirs = call.gather(&root, vec![]).unwrap();
    assert_eq!(dirs.directory(&dirs.items[0].key).unwrap(), custom);
    fs::write(&file, b"changed file").unwrap();
    assert!(items.resolve(&key, true).is_err());
    assert!(call.gather(&root, vec![]).unwrap().items.is_empty());
    call.args = json!({"dialogMode":"open"});
    let late = make(&custom.join("过期.pdf"));
    call.saved = Some(Default::default());
    drop(active);
    late.write(b"late", || true).unwrap();
    assert!(call.gather(&root, vec![]).unwrap().items.is_empty());
    fs::remove_dir_all(&root).unwrap();
}
