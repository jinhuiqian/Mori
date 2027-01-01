//! Single worker for one launcher window. Adjacent lookups can replace
//! each other, but user actions and view boundaries always remain ordered.
use super::*;
use super::disk::scan;
use std::sync::{Mutex, Weak};
mod search;
mod indexer;
pub(in crate::workspace::desktop) use indexer::{setup, SETUP};
pub(in crate::workspace::desktop) use search::has_file_index;
type QueryResult<T> = std::result::Result<T, &'static str>;

#[derive(Default)]
struct Work {
    cancelled: std::sync::atomic::AtomicBool,
    hwnd: usize,
}
impl Work {
    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release)
    }
    fn checkpoint(&self) -> bool {
        !self.cancelled.load(Ordering::Acquire)
    }
}

struct Search {
    queued: Mutex<Option<Call>>,
    job: Work,
}
enum WorkItem {
    Command(Call),
    Query(Arc<Search>),
}
pub(in super::super) struct FileQueries {
    tx: mpsc::SyncSender<WorkItem>,
    last: Weak<Search>,
}
impl Drop for FileQueries {
    fn drop(&mut self) {
        if let Some(old) = self.last.upgrade() {
            old.job.cancel();
        }
    }
}
impl FileQueries {
    pub fn start(profile: PathBuf) -> Option<Self> {
        let (tx, rx) = mpsc::sync_channel(5);
        std::thread::Builder::new()
            .name("mori-index".into())
            .spawn(move || run(rx, profile))
            .ok()?;
        Some(Self {
            tx,
            last: Weak::new(),
        })
    }
    pub fn send(&mut self, c: Call) -> bool {
        let lookup = c.method() == "fileSearch.query";
        if let Some(last) = self.last.upgrade() {
            if lookup {
                let Ok(mut pending) = last.queued.lock() else {
                    return false;
                };
                if pending.is_some() {
                    let prior = pending.replace(c);
                    drop(pending);
                    if let Some(old) = prior {
                        old.finish(Err(STALE));
                    }
                    return true;
                }
            }
            if lookup || matches!(c.method(), "fileSearch.open" | "fileSearch.close") {
                last.job.cancel();
            }
        }
        self.last = Weak::new();
        if !lookup {
            return self.tx.try_send(WorkItem::Command(c)).is_ok();
        }
        let entry = Arc::new(Search {
            queued: Mutex::new(Some(c)),
            job: Work::default(),
        });
        self.last = Arc::downgrade(&entry);
        self.tx.try_send(WorkItem::Query(entry)).is_ok()
    }
}

fn run(rx: mpsc::Receiver<WorkItem>, profile: PathBuf) {
    let mut query = String::new();
    let mut next = 0;
    let mut active = String::new();
    let mut entries = BTreeMap::<String, disk::scan::FileRef>::new();
    while let Ok(item) = rx.recv() {
        let (c, search) = match item {
            WorkItem::Command(call) => (call, None),
            WorkItem::Query(slot) => {
                let Some(call) = slot.queued.lock().ok().and_then(|mut v| v.take()) else {
                    continue;
                };
                (call, Some(slot))
            }
        };
        if !c.live() {
            continue;
        }
        let a = &c.request["arguments"];
        let view = text(a, "view");
        let result = (|| match c.method() {
            "fileSearch.open" => {
                active = view.into();
                next = 0;
                query.clear();
                entries.clear();
                if !has_file_index() && a["enable"] == true {
                    // Setup runs only on the explicit launcher action.
                    let work = Work { hwnd: c.owner, ..Work::default() };
                    let state = indexer::offline(&profile, &work, None)?;
                    if !state.waiting() {
                        indexer::activate(&profile, &work, state)?;
                    }
                    for _ in 0..20 {
                        if !c.live() || has_file_index() { break; }
                        std::thread::sleep(std::time::Duration::from_millis(100));
                    }
                }
                ok(json!({"status":if has_file_index(){"ready"}else{"missing"}}))
            }
            "fileSearch.close" => {
                if active == view {
                    active.clear();
                    next = 0;
                    query.clear();
                    entries.clear()
                }
                ok(json!({}))
            }
            "fileSearch.query" if active == view => {
                let term = text(a, "text");
                let offset = crate::data::number(a, "offset") as usize;
                if offset != 0 && (term != query || offset != next) {
                    return Err(STALE);
                }
                let job = &search.as_ref().ok_or(STALE)?.job;
                let (total, found) = search::quick_files(term, offset, job)?;
                if !job.checkpoint() || !c.live() { return Err(STALE); }
                if offset == 0 {
                    entries.clear();
                    query = term.to_owned();
                }
                next = offset.saturating_add(search::PAGE);
                let mut rows = vec![];
                for (i, f) in found.into_iter().enumerate() {
                    let id = format!("{}-{i}", c.serial);
                    let name = f.label();
                    rows.push(
                        json!({"id":id,"path":f.path,"name":name,"directory":f.path.parent(),
                        "modifiedAt":f.changed_at().max(0), "isDirectory":f.dir,
                        "revealOnly":!f.dir&&!documents::viewable(&name)}),
                    );
                    entries.insert(id, f);
                }
                ok(json!({"rows":rows,"total":total,"offset":offset,"next":next}))
            }
            "fileSearch.action" if active == view => {
                let old = entries.get(text(a, "id")).ok_or(STALE)?;
                let f = disk::scan::FileRef::from_path(old.path.clone(), false).ok_or(STALE)?;
                if old.stamp != f.stamp || old.serial != f.serial || old.dir != f.dir {
                    return Err(STALE);
                }
                file(&c, f.path, text(a, "action"))
            }
            _ => Err(STALE),
        })();
        if c.serial != 0 {
            c.finish(result)
        }
    }
}

#[test]
fn typing_replaces_waiting_queries_and_preserves_explicit_actions() {
    let (tx, rx) = mpsc::sync_channel(5);
    let mut inbox = FileQueries {
        tx,
        last: Weak::new(),
    };
    let (out, answers) = mpsc::channel();
    let call = |serial, method: &str| Call {
        token: 1,
        serial,
        owner: 0,
        device: "local".into(),
        epoch: Arc::new(AtomicU64::new(1)),
        env: Default::default(),
        recipient: None,
        out: out.clone(),
        request: json!({"method":method,"arguments":{"view":"one","text":format!("文件{serial}")}}),
    };
    for i in 1..=50 {
        assert!(inbox.send(call(i, "fileSearch.query")));
    }
    assert_eq!(answers.try_iter().count(), 49);
    let WorkItem::Query(running) = rx.try_recv().unwrap() else {
        panic!("query")
    };
    assert_eq!(running.queued.lock().unwrap().take().unwrap().serial, 50);
    assert!(rx.try_recv().is_err());
    assert!(inbox.send(call(51, "fileSearch.query")));
    assert!(!running.job.checkpoint());
    assert!(inbox.send(call(52, "fileSearch.action")));
    assert!(inbox.send(call(53, "fileSearch.query")));
    let WorkItem::Query(first) = rx.try_recv().unwrap() else {
        panic!("first")
    };
    assert_eq!(first.queued.lock().unwrap().as_ref().unwrap().serial, 51);
    let WorkItem::Command(action) = rx.try_recv().unwrap() else {
        panic!("action")
    };
    assert_eq!(action.serial, 52);
    let WorkItem::Query(next) = rx.try_recv().unwrap() else {
        panic!("next")
    };
    drop(inbox);
    assert!(!next.job.checkpoint());
}
