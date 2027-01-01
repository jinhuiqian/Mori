//! Android's file_send, file_fetch and receipt protocol. The authenticated
//! TLS stream is shared with companion discovery, not with the UI thread.
use super::super::link::{send, Channel, Gate};
use super::*;
use std::{
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Security::Cryptography::*,
    Storage::FileSystem::{MoveFileExW, MOVEFILE_WRITE_THROUGH},
};
pub(crate) struct Digest(BCRYPT_HASH_HANDLE);
impl Drop for Digest {
    fn drop(&mut self) {
        unsafe {
            BCryptDestroyHash(self.0);
        }
    }
}
impl Digest {
    pub(crate) fn new() -> Result<Self> {
        let mut handle = null_mut();
        if unsafe {
            BCryptCreateHash(
                BCRYPT_SHA256_ALG_HANDLE,
                &mut handle,
                null_mut(),
                0,
                null(),
                0,
                0,
            )
        } < 0
        {
            return Err(IO);
        }
        Ok(Self(handle))
    }
    pub(crate) fn add(&mut self, s: &[u8]) -> Result<()> {
        if unsafe { BCryptHashData(self.0, s.as_ptr(), s.len() as u32, 0) } < 0 {
            return Err(IO);
        }
        Ok(())
    }
    // The retained prefix is read only once. Keep the same running hash
    // for the final file check after the phone accepts the resume point.
    pub(crate) fn prefix(&self) -> Result<String> {
        let mut copy = null_mut();
        if unsafe { BCryptDuplicateHash(self.0, &mut copy, null_mut(), 0, 0) } < 0 {
            return Err(IO);
        }
        Self(copy).finish()
    }
    pub(crate) fn finish(self) -> Result<String> {
        let mut bytes = [0; 32];
        if unsafe { BCryptFinishHash(self.0, bytes.as_mut_ptr(), 32, 0) } < 0 {
            return Err(IO);
        }
        Ok(bytes.iter().map(|v| format!("{v:02X}")).collect())
    }
}
pub(super) fn digest_file(path: &Path, limit: u64) -> Result<String> {
    digest_while(path, limit, || true)
}
fn digest_while(path: &Path, limit: u64, live: impl Fn() -> bool) -> Result<String> {
    if !live() {
        return Err(IO);
    }
    let mut file = flight::Checked(File::open(path).map_err(|_| IO)?, &live);
    let mut buf = vec![0; 65536];
    let mut left = limit;
    let mut h = Digest::new()?;
    while left > 0 {
        let n = left.min(buf.len() as u64) as usize;
        file.read_exact(&mut buf[..n]).map_err(|_| IO)?;
        h.add(&buf[..n])?;
        left -= n as u64;
    }
    if !live() {
        return Err(IO);
    }
    h.finish()
}
fn error(c: &mut Channel, reason: &str) -> io::Result<()> {
    send(c, &json!({"ok":false,"reason":reason}))
}
fn receipt(c: &mut Channel, j: &Job, duplicate: bool) -> io::Result<()> {
    send(
        c,
        &json!({"ok":true,"reason":"file_saved","size":j.size,"name":j.target,"sha256":j.hash,"resume":1,"duplicate":duplicate}),
    )
}
fn bad() -> io::Error {
    io::ErrorKind::InvalidData.into()
}
fn stopped() -> io::Error {
    io::ErrorKind::Interrupted.into()
}
fn commit_without_replacing(part: &Path, dest: &Path) -> bool {
    // The destination must never be replaced, even if another app saves it during transfer.
    // MoveFileExW has a separate path-length limit even for a valid
    // 180-unit filename in a deep receiving folder.
    let w = store::move_path;
    unsafe { MoveFileExW(w(part).as_ptr(), w(dest).as_ptr(), MOVEFILE_WRITE_THROUGH) != 0 }
}
impl Hub {
    // Cancellation and final rename must have one winner. Keep the existing
    // durable target reservation for crash recovery, and serialize only the
    // final same-volume rename with the terminal journal transition.
    fn finish_incoming(
        &self,
        gate: &Gate,
        expected: &Job,
        name: &str,
        source: &Path,
    ) -> Result<Job> {
        self.change(&expected.id, |job| {
            if !gate.live()
                || job.state != State::Incoming
                || !job.inbound
                || job.wire != expected.wire
                || job.hash != expected.hash
                || job.target != name
            {
                return Err("file_cancelled");
            }
            job.verify_folder()?;
            let path = self.path(job);
            if !commit_without_replacing(source, &path) {
                if io::Error::last_os_error().raw_os_error()
                    == Some(windows_sys::Win32::Foundation::ERROR_NOT_SAME_DEVICE as i32)
                {
                    return Err("another_volume");
                }
                if path.exists() {
                    return Err("name_taken");
                }
                return Err(IO);
            }
            job.done.set(job.size);
            job.state = State::Received;
            job.failure = None;
            Ok(job.clone())
        })
        .inspect(|_| {
            // Publish only after the final rename and journal commit. No
            // directory watcher or timer runs when a device is idle.
            self.inbox_generation.fetch_add(1, Ordering::Release);
        })
    }
    fn cancel_incoming(&self, wire: &str, digest: Option<&str>) -> Result<Option<Job>> {
        let result = self.commit_if(None, |jobs, _| {
            let job = jobs
                .iter_mut()
                .find(|j| j.inbound && j.id == wire && j.wire == wire)
                .ok_or("file_missing")?;
            if digest.is_some_and(|v| !hash(v) || !v.eq_ignore_ascii_case(&job.hash)) {
                return Err("file_conflict");
            }
            if job.state == State::Received {
                return Ok((Some(job.clone()), false));
            }
            let changed = job.state != State::Cancelled;
            job.state = State::Cancelled;
            Ok((None, changed))
        })?;
        if result.is_none() {
            let _ = fs::remove_file(self.part(wire));
        }
        Ok(result)
    }
    fn cancellations(jobs: &[Job]) -> Vec<Value> {
        jobs.iter()
            .filter(|j| {
                !j.inbound && j.state == State::Cancelled && !j.cancel_confirmed && hash(&j.hash)
            })
            .take(24)
            .map(|j| {
                let mut notice = json!({"id":j.wire,"sha256":j.hash});
                if let Some(prior) = &j.retry_of {
                    // The retry may be cancelled before it ever reached the phone.
                    notice["retryOf"] = json!(prior);
                    notice["name"] = json!(j.name);
                    notice["size"] = json!(j.size);
                }
                notice
            })
            .collect()
    }
    fn offer(&self, gate: &Gate, c: &mut Channel, watch: bool) -> io::Result<()> {
        while gate.live() {
            let (mut message, version) = {
                let state = self.snapshot().map_err(|_| bad())?;
                let jobs = &state.jobs;
                let mut files = vec![];
                if let Some(j) = jobs
                    .iter()
                    .filter(|j| !j.inbound && matches!(j.state, State::Queued | State::Waiting))
                    .min_by_key(|j| (j.state != State::Waiting, j.size, j.at))
                {
                    let mut entry =
                        json!({"id":j.wire,"name":j.name,"size":j.size,"sha256":j.hash,"resume":1});
                    if let Some(prior) = &j.retry_of {
                        entry["retryOf"] = json!(prior);
                    }
                    files.push(entry);
                }
                let cancelled = Self::cancellations(jobs);
                (
                    json!({"ok":true,"reason":"update","files":files,"cancelledFiles":cancelled,"fileResume":1}),
                    state.version,
                )
            };
            // The persistent watch carries file offers only, including for older phones.
            if !watch {
                message["release"] = gate.updates.manifest(gate).unwrap_or(Value::Null);
            }
            if !gate.live() {
                return Err(stopped());
            }
            send(c, &message)?;
            if !watch {
                break;
            }
            let guard = self.data.lock().map_err(|_| bad())?;
            let _wait = self
                .changed
                .wait_timeout_while(guard, Duration::from_secs(8), |s| {
                    gate.live() && s.version == version
                })
                .map_err(|_| bad())?;
        }
        Ok(())
    }
    fn fetch(&self, gate: &Gate, c: &mut Channel, req: &Value, wire: &str) -> io::Result<()> {
        let row = self.change_wire(wire, |j| {
            if !matches!(j.state, State::Queued | State::Waiting) {
                return Err("file_busy");
            }
            j.state = State::Sending;
            Ok(j.clone())
        });
        let row = match row {
            Ok(v) => v,
            Err(e) => return error(c, if e == "file_busy" { e } else { "file_missing" }),
        };
        let mut phase = State::Queued;
        let sent = (|| {
            let watch = self
                .watch(&row.id, &row.wire, State::Sending, Some(&c.get_ref().sock))
                .map_err(|_| stopped())?;
            let live = || watch.live() && gate.live();
            let path = self.path(&row);
            if !documents::regular(&path) || fs::metadata(&path)?.len() != row.size {
                phase = State::Failed;
                return error(c, "file_source");
            }
            let offset = req
                .get("offset")
                .map_or(0, |v| v.as_u64().unwrap_or(u64::MAX));
            if offset > row.size {
                return error(c, "file_offset");
            }
            if offset > 0 || req["prefixSha256"].is_string() {
                let prefix = digest_while(&path, offset, live).map_err(|_| bad())?;
                if !req["prefixSha256"]
                    .as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case(&prefix))
                {
                    return error(c, "file_prefix");
                }
            }
            if !live() {
                return Err(stopped());
            }
            let mut input = File::open(path)?;
            input.seek(SeekFrom::Start(offset))?;
            send(
                c,
                &json!({"ok":true,"reason":"file_download","size":row.size,"sha256":row.hash,"offset":offset,"resume":1}),
            )?;
            let mut pos = offset;
            let mut last = Instant::now();
            let mut buf = vec![0; 65536];
            while pos < row.size {
                if !live() {
                    return Err(stopped());
                }
                let n = (row.size - pos).min(65536) as usize;
                input.read_exact(&mut buf[..n])?;
                if !live() {
                    return Err(stopped());
                }
                c.get_mut().write_all(&buf[..n])?;
                pos += n as u64;
                if last.elapsed() >= Duration::from_millis(120) {
                    self.progress(&row.id, &row.wire, State::Sending, pos)
                        .map_err(|_| stopped())?;
                    last = Instant::now()
                }
            }
            c.get_mut().flush()?;
            phase = State::Waiting;
            Ok(())
        })();
        let _ = self.commit_if(None, |rows, _| {
            if let Some(j) = rows
                .iter_mut()
                .find(|j| j.id == row.id && j.state == State::Sending && j.wire == row.wire)
            {
                j.state = phase;
                j.failure = (phase == State::Failed).then_some(Failure::Source);
                if phase == State::Waiting {
                    j.done.set(j.size)
                }
                return Ok(((), true));
            }
            Ok(((), false))
        });
        sent
    }
    fn change_wire<T>(&self, key: &str, f: impl FnOnce(&mut Job) -> Result<T>) -> Result<T> {
        self.commit(|rows| {
            f(rows
                .iter_mut()
                .find(|j| !j.inbound && j.wire == key)
                .ok_or(IO)?)
        })
    }
    fn receive(&self, gate: &Gate, c: &mut Channel, offer: &Value) -> io::Result<()> {
        let key = offer["id"].as_str().unwrap_or("");
        let label = offer["name"].as_str().unwrap_or("");
        let size = offer["size"].as_u64().unwrap_or(u64::MAX);
        let sha = offer["sha256"].as_str().unwrap_or("").to_ascii_uppercase();
        if !id(key) || !name(label) || size > LIMIT || !hash(&sha) {
            return error(c, "file_invalid");
        }
        let folder = self.destination();
        let active = self.commit(|jobs| {
            if let Some(j) = jobs.iter_mut().find(|j| j.id == key) {
                if !j.inbound || j.name != label || j.hash != sha || j.size != size {
                    return Err("file_conflict");
                }
                match j.state {
                    State::Received if documents::regular(&self.path(j)) => return Ok(j.clone()),
                    State::Cancelled => return Err("file_cancelled"),
                    State::Incoming => return Err("file_busy"),
                    _ => {}
                }
                j.state = State::Incoming;
                return Ok(j.clone());
            }
            if jobs.iter().any(|j| j.state == State::Incoming) {
                return Err("file_busy");
            }
            let job = Job {
                id: key.to_owned(),
                name: label.into(),
                wire: key.into(),
                retry_of: None,
                cancel_confirmed: false,
                hash: sha,
                size,
                inbound: true,
                at: planner::now(),
                done: Progress::default(),
                state: State::Incoming,
                batch: 0,
                observed: None,
                failure: None,
                target: String::new(),
                folder: folder.clone()?,
                camera: offer["camera"] == true,
            };
            jobs.insert(0, job.clone());
            Ok(job)
        });
        let job = match active {
            Ok(j) => j,
            Err(e) => return error(c, if e.starts_with("file_") { e } else { "file_io" }),
        };
        if job.verify_folder().is_err() {
            let _ = self.change(key, |j| {
                if j.state == State::Incoming {
                    j.state = State::Interrupted
                }
                Ok(())
            });
            return error(c, "file_io");
        }
        if job.state == State::Received {
            let watch = self
                .watch(key, &job.wire, State::Received, Some(&c.get_ref().sock))
                .map_err(|_| stopped())?;
            let p = self.path(&job);
            if fs::metadata(&p)?.len() == size
                && digest_while(&p, size, || watch.live() && gate.live())
                    .ok()
                    .as_ref()
                    == Some(&job.hash)
            {
                return receipt(c, &job, true);
            }
            return error(c, "file_conflict");
        }
        let part = self.part(key);
        let result = (|| {
            let watch = self
                .watch(key, &job.wire, State::Incoming, Some(&c.get_ref().sock))
                .map_err(|_| stopped())?;
            let live = || watch.live() && gate.live();
            let dir = job.inbox(&self.root);
            if job.folder.is_none() {
                documents::safe_dir(&dir).map_err(|_| bad())?
            }
            if part.is_symlink() {
                return Err(bad());
            }
            let mut output = OpenOptions::new()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(&part)?;
            if offer["restart"] == true || output.metadata()?.len() > size {
                output.set_len(0)?
            }
            let mut pos = output.seek(SeekFrom::End(0))?;
            let prefix = digest_while(&part, pos, live).map_err(|_| bad())?;
            send(
                c,
                &json!({"ok":true,"reason":"file_ready","resume":1,"offset":pos,"prefixSha256":prefix}),
            )?;
            let mut last = Instant::now();
            let mut buf = vec![0; 65536];
            while pos < size {
                if !live() {
                    return Err(stopped());
                }
                let amount = (size - pos).min(65536) as usize;
                let n = c.read(&mut buf[..amount])?;
                if n == 0 {
                    return Err(bad());
                }
                if !live() {
                    return Err(stopped());
                }
                output.write_all(&buf[..n])?;
                pos += n as u64;
                if last.elapsed() >= Duration::from_millis(120) {
                    self.progress(key, &job.wire, State::Incoming, pos)
                        .map_err(|_| stopped())?;
                    last = Instant::now();
                }
            }
            if !live() {
                return Err(stopped());
            }
            output.sync_all()?;
            drop(output);
            if digest_while(&part, size, live).map_err(|_| bad())? != job.hash {
                let _ = fs::remove_file(&part);
                let _ = self.change(key, |j| {
                    if j.state == State::Incoming {
                        j.failure = Some(Failure::Hash);
                        j.state = State::Failed
                    }
                    Ok(())
                });
                return error(c, "file_hash");
            }
            for n in 0..10000 {
                if !live() {
                    return Err(stopped());
                }
                let target = transfer_name(label, n, false).ok_or_else(bad)?;
                let path = dir.join(&target);
                if path.try_exists()? {
                    continue;
                }
                self.change(key, |j| {
                    if j.state != State::Incoming || !gate.live() {
                        return Err(IO);
                    }
                    j.target = target.clone();
                    Ok(())
                })
                .map_err(|_| stopped())?;
                let result = match self.finish_incoming(gate, &job, &target, &part) {
                    Err("another_volume") => {
                        // Copy and validate outside the writer lock. The same
                        // guard runs again before exposing the sibling file.
                        let mut tx = documents::Transaction::default();
                        let stage =
                            dir.join(format!(".mori-{}.part", draft::id().ok_or_else(bad)?));
                        if !live() {
                            return Err(stopped());
                        }
                        if !documents::regular(&part) {
                            return Err(bad());
                        }
                        let input = flight::Checked(File::open(&part)?, live);
                        let (len, sha) =
                            documents::copy_stream(input, size, &stage, LIMIT, &mut tx)
                                .map_err(|_| bad())?;
                        if len != size || !sha.eq_ignore_ascii_case(&job.hash) {
                            return Err(bad());
                        }
                        let answer = self.finish_incoming(gate, &job, &target, &stage);
                        if answer.is_ok() {
                            tx.commit();
                            let _ = fs::remove_file(&part);
                        }
                        answer
                    }
                    other => other,
                };
                let delivered = match result {
                    Ok(row) => row,
                    Err("name_taken") => continue,
                    Err("file_cancelled") => return Err(stopped()),
                    Err(_) => return Err(bad()),
                };
                if delivered.camera
                    && delivered.name.to_ascii_lowercase().ends_with(".jpg")
                    && gate.live()
                    && self.collect(&delivered).is_err()
                {
                    self.warn("照片已保存到接收文件夹，未能加入收纳盒。");
                }
                return receipt(c, &delivered, false);
            }
            Err(bad())
        })();
        if result.is_err() {
            let cancelled = self.commit_if(None, |rows, _| {
                let Some(j) = rows.iter_mut().find(|j| j.id == key && j.wire == job.wire) else {
                    return Ok((true, false));
                };
                if j.state == State::Incoming {
                    j.state = State::Interrupted;
                    return Ok((false, true));
                }
                Ok((j.state == State::Cancelled, false))
            });
            if cancelled == Ok(true) {
                let _ = fs::remove_file(part);
            }
        }
        result
    }
    fn record_result(&self, wire: &str, digest: &str, success: bool, error: &str) -> Result<()> {
        if !hash(digest) {
            return Err(IO);
        }
        self.commit_if(None, |jobs, _| {
            let j = jobs
                .iter_mut()
                .find(|j| !j.inbound && j.wire == wire && j.hash.eq_ignore_ascii_case(digest))
                .ok_or(IO)?;
            let prior = (j.state, j.failure, j.cancel_confirmed);
            if success {
                // The exact phone receipt wins if publication beat the cancel.
                // This never requeues the file or changes a newer attempt.
                j.cancel_confirmed |= j.state == State::Cancelled;
                j.failure = None;
                j.state = State::Delivered;
                j.done.set(j.size);
            } else if j.state != State::Delivered {
                j.cancel_confirmed |= error == "file_cancelled";
                if j.state != State::Cancelled {
                    j.failure = Failure::reported(error);
                    j.state = if j.cancel_confirmed {
                        State::Cancelled
                    } else {
                        State::Failed
                    };
                }
            }
            Ok(((), prior != (j.state, j.failure, j.cancel_confirmed)))
        })
    }
    fn retry_from_peer(&self, wire: &str, digest: &str) -> Result<String> {
        if !hash(digest) {
            return Err(IO);
        }
        self.commit_if(None, |jobs, _| {
            let j = jobs
                .iter_mut()
                .find(|j| {
                    !j.inbound
                        && (j.wire == wire || j.retry_of.as_deref() == Some(wire))
                        && j.hash.eq_ignore_ascii_case(digest)
                })
                .ok_or(IO)?;
            if j.wire != wire && matches!(j.state, State::Queued | State::Sending | State::Waiting)
            {
                return Ok((j.wire.clone(), false));
            }
            // A delayed phone-side retry cannot resend an already completed
            // or cancelled item. Explicit desktop resends use the local edit.
            if j.wire != wire || j.state != State::Failed || !documents::regular(&self.path(j)) {
                return Err(IO);
            }
            j.requeue(0)?;
            Ok((j.wire.clone(), true))
        })
    }
    pub fn handle(&self, gate: &Gate, c: &mut Channel, req: &Value) -> io::Result<()> {
        let wire = req["transferId"].as_str().unwrap_or("");
        let digest = req["sha256"].as_str().unwrap_or("");
        let kind = req["kind"].as_str().unwrap_or("");
        match kind {
            "update_check" | "update_watch" => self.offer(gate, c, kind == "update_watch"),
            "file_send" => self.receive(gate, c, &req["file"]),
            _ if !id(wire) => error(c, "file_invalid"),
            "file_fetch" => self.fetch(gate, c, req, wire),
            "file_result" => {
                let ok = self
                    .record_result(
                        wire,
                        digest,
                        req["success"] == true,
                        req["error"].as_str().unwrap_or(""),
                    )
                    .is_ok();
                send(
                    c,
                    &json!({"ok":ok,"reason":if ok{"file_confirmed"}else{"file_missing"}}),
                )
            }
            "file_cancel" => {
                let expected = req.get("sha256").map(|v| v.as_str().unwrap_or(""));
                match self.cancel_incoming(wire, expected) {
                    Ok(None) => send(c, &json!({"ok":true,"reason":"file_cancelled"})),
                    Ok(Some(saved)) => {
                        let path = self.path(&saved);
                        if saved.verify_folder().is_ok()
                            && documents::regular(&path)
                            && fs::metadata(&path).is_ok_and(|meta| meta.len() == saved.size)
                            && digest_file(&path, saved.size).ok().as_ref() == Some(&saved.hash)
                        {
                            receipt(c, &saved, true)
                        } else {
                            error(c, "file_conflict")
                        }
                    }
                    Err("file_missing") => error(c, "file_missing"),
                    Err("file_conflict") => error(c, "file_conflict"),
                    Err(_) => error(c, "file_io"),
                }
            }
            "file_retry" => match self.retry_from_peer(wire, digest) {
                Ok(next) => send(
                    c,
                    &json!({"ok":true,"reason":"file_requeued","transferId":next}),
                ),
                Err(_) => error(c, "file_missing"),
            },
            _ => Err(bad()),
        }
    }
}
#[test]
fn cancellation_receipt_is_terminal_and_only_wakes_the_watch_once() {
    let root = std::env::temp_dir().join(format!("mori-cancel-{}", draft::id().unwrap()));
    fs::create_dir_all(&root).unwrap();
    let path = root.join("draft.md");
    fs::write(&path, b"only the fixture").unwrap();
    let hub = Hub::load(&root).unwrap();
    hub.prepare(&path).unwrap();
    let sent = hub.snapshot().unwrap().jobs[0].clone();
    hub.cancel(&sent.id, &sent.wire).unwrap();
    assert_eq!(Hub::cancellations(&hub.snapshot().unwrap().jobs).len(), 1);
    assert!(hub
        .record_result(&sent.wire, &"0".repeat(64), false, "file_cancelled")
        .is_err());
    assert!(hub.retry_from_peer(&sent.wire, &sent.hash).is_err());
    hub.record_result(&sent.wire, &sent.hash, false, "file_cancelled")
        .unwrap();
    let state = hub.snapshot().unwrap();
    assert!(Hub::cancellations(&state.jobs).is_empty());
    hub.record_result(&sent.wire, &sent.hash, false, "file_cancelled")
        .unwrap();
    assert!(Arc::ptr_eq(&state, &hub.snapshot().unwrap()));
    let hub = Hub::load(&root).unwrap();
    assert!(Hub::cancellations(&hub.snapshot().unwrap().jobs).is_empty());
    hub.retry(&sent.id, &sent.wire).unwrap();
    assert!(hub
        .record_result(&sent.wire, &sent.hash, false, "file_cancelled")
        .is_err());
    let fresh = hub.snapshot().unwrap();
    assert!(!fresh.jobs[0].cancel_confirmed && fresh.jobs[0].retry_of.is_none());
    assert_eq!(fresh.jobs[0].state, State::Queued);
    let attempt = &fresh.jobs[0].wire;
    hub.record_result(attempt, &sent.hash, false, "file_space")
        .unwrap();
    let queued = hub.retry_from_peer(attempt, &sent.hash).unwrap();
    hub.cancel(&sent.id, &queued).unwrap();
    let notices = Hub::cancellations(&hub.snapshot().unwrap().jobs);
    assert_eq!(notices[0]["retryOf"], attempt.as_str());
    assert_eq!(notices[0]["name"], "draft.md");
    assert_eq!(notices[0]["id"], queued);
    assert!(hub.record_result(attempt, &sent.hash, true, "").is_err());
    assert!(hub
        .record_result(&queued, &"0".repeat(64), true, "")
        .is_err());
    assert_eq!(hub.snapshot().unwrap().jobs[0].state, State::Cancelled);
    hub.record_result(&queued, &sent.hash, true, "").unwrap();
    let saved = hub.snapshot().unwrap();
    assert_eq!(saved.jobs[0].label(), "手机已保存");
    assert!(Hub::cancellations(&saved.jobs).is_empty());
    hub.record_result(&queued, &sent.hash, false, "file_cancelled")
        .unwrap();
    assert!(Arc::ptr_eq(&saved, &hub.snapshot().unwrap()));
    assert_eq!(
        Hub::load(&root).unwrap().snapshot().unwrap().jobs[0].state,
        State::Delivered
    );
    fs::remove_dir_all(root).unwrap();
}
