//! Only the common dialog requires a filesystem attachment. A pending reply
//! owns its file. Once accepted, leave it readable for asynchronous upload.
use super::*;
use std::{
    collections::VecDeque,
    sync::Mutex,
    time::{Duration, Instant},
};
const TTL: Duration = Duration::from_secs(3600);
static LEASES: Mutex<VecDeque<(Instant, Attachment)>> = Mutex::new(VecDeque::new());
pub(crate) struct Attachment {
    pub path: PathBuf,
    stamp: (u64, u64, u64),
}
impl Drop for Attachment {
    fn drop(&mut self) {
        if metadata(&self.path, false) == Some(self.stamp) && shelf::valid(&self.path) {
            let _ = fs::remove_file(&self.path);
        }
    }
}
impl Attachment {
    pub fn create(mut png: Vec<u8>, live: &AtomicBool) -> Result<Self> {
        let result = (|| {
            let parent = std::env::temp_dir().join("Mori");
            documents::safe_dir(&parent)?;
            let root = parent.join("Attachments");
            documents::safe_dir(&root)?;
            if !shelf::valid(&root) {
                return Err(WRITE);
            }
            // Reclaim our expired exports after an interrupted session.
            if let Ok(items) = fs::read_dir(&root) {
                for entry in items.take(256).flatten() {
                    let name = entry.file_name();
                    let Some(id) = name
                        .to_str()
                        .and_then(|n| n.strip_prefix("截图-Mori-"))
                        .and_then(|n| n.strip_suffix(".png"))
                    else {
                        continue;
                    };
                    if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
                        continue;
                    }
                    let path = entry.path();
                    if documents::regular(&path)
                        && entry
                            .metadata()
                            .ok()
                            .and_then(|m| m.modified().ok())
                            .and_then(|t| t.elapsed().ok())
                            .is_some_and(|d| d > TTL)
                    {
                        let _ = fs::remove_file(path);
                    }
                }
            }
            Self::write(&root, &png, live)
        })();
        png.fill(0);
        result
    }
    fn write(root: &Path, png: &[u8], live: &AtomicBool) -> Result<Self> {
        if !live.load(Ordering::Acquire) {
            return Err(STALE);
        }
        let path = root.join(format!("截图-Mori-{}.png", draft::id().ok_or(WRITE)?));
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .share_mode(0)
            .open(&path)
            .map_err(|_| WRITE)?;
        let saved = file.write_all(png).and_then(|_| file.flush());
        drop(file);
        if saved.is_ok() && live.load(Ordering::Acquire) {
            if let Some(stamp) = metadata(&path, false) {
                return Ok(Self { path, stamp });
            }
        }
        let _ = fs::remove_file(path);
        Err(WRITE)
    }
    pub fn handoff(self) {
        let mut leases = LEASES.lock().unwrap_or_else(|e| e.into_inner());
        let idle = leases.is_empty();
        leases.push_back((Instant::now() + TTL, self));
        if idle
            && thread::Builder::new()
                .name("mori-attachments".into())
                .spawn(|| loop {
                    let mut leases = LEASES.lock().unwrap_or_else(|e| e.into_inner());
                    let Some((until, _)) = leases.front() else {
                        return;
                    };
                    let delay = until.saturating_duration_since(Instant::now());
                    if delay.is_zero() {
                        leases.pop_front();
                        if leases.is_empty() {
                            return;
                        }
                    }
                    drop(leases);
                    thread::sleep(delay);
                })
                .is_err()
        {
            // A consumer may already be reading this file. The next export
            // will reclaim it by age if no expiry thread could be created.
            if let Some((_, mut item)) = leases.pop_back() {
                item.path.clear()
            }
        }
    }
}
#[test]
fn attachment_not_published_on_cancel() {
    let base = std::env::temp_dir().join(format!("mori-expire-{}", draft::id().unwrap()));
    fs::create_dir(&base).unwrap();
    let active = AtomicBool::new(true);
    let temp = Attachment::write(&base, b"fixture", &active).unwrap();
    let path = temp.path.clone();
    assert_eq!(fs::read(&path).unwrap(), b"fixture");
    drop(temp);
    assert!(!path.exists());
    active.store(false, Ordering::Release);
    assert!(Attachment::write(&base, b"fixture", &active).is_err());
    fs::remove_dir(base).unwrap();
}
