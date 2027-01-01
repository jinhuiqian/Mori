use super::super::files::protocol::Digest;
use super::*;
use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
use std::{
    fs::{self, OpenOptions},
    io::{Seek, SeekFrom},
};
use windows_sys::Win32::Storage::FileSystem::{
    GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE,
};

struct Incoming {
    id: String,
    state: Value,
}
struct Outgoing {
    id: String,
    accepted: Option<String>,
    revision: u64,
    rows: Vec<Value>,
}
struct Exchange {
    history: bool,
    accepted: Option<String>,
    enabled: bool,
    cursor: mori_sync::ExchangeCursor,
    sent: Option<u64>,
    incoming: Option<Incoming>,
    outgoing: Option<Outgoing>,
}
impl Exchange {
    fn confirmed(&self, revision: u64) -> bool {
        self.enabled
            && self.accepted.is_some()
            && self.incoming.is_none()
            && self.outgoing.is_none()
            && self.sent == Some(revision)
    }
    fn new(history: bool, enabled: bool) -> Self {
        Self {
            history,
            accepted: None,
            enabled,
            cursor: Default::default(),
            sent: None,
            incoming: None,
            outgoing: None,
        }
    }
    fn prefix(&self) -> &'static str {
        if self.history {
            "history"
        } else {
            "todo"
        }
    }
    fn pump(&mut self, c: &mut Channel, gate: &Arc<Gate>) -> io::Result<()> {
        // Establish this pairing's history vector before exposing any PC rows.
        // A new phone can then delete a just-received row immediately.
        if !self.enabled || self.outgoing.is_some() || self.accepted.is_none() {
            return Ok(());
        }
        let rev = gate.revs[self.history as usize].load(Ordering::Acquire);
        if self.sent == Some(rev) {
            return Ok(());
        }
        let Ok(mut state) = gate.call(Operation::Pull(self.history)) else {
            self.pause(gate);
            return send(
                c,
                &json!({"kind":format!("{}_error",self.prefix()),"id":"store"}),
            );
        };
        let Value::Array(rows) = state["rows"].take() else {
            return Err(bad());
        };
        state.as_object_mut().ok_or_else(bad)?.remove("rows");
        let id = draft::id().ok_or_else(bad)?;
        if !self.history {
            let schema = if rows.iter().any(|r| {
                r["kind"] == "routineCheck"
                    || !r["fields"]["note"].is_null()
                    || !r["fields"]["definition"]["value"]["checks"].is_null()
                    || r["kind"] == "attachment"
                        && r["fields"]["parent"]["value"]
                            .as_str()
                            .is_some_and(|s| s.contains("_day_"))
            }) {
                3
            } else if rows
                .iter()
                .any(|r| r["kind"].as_str().is_some_and(|s| s.starts_with("routine")))
            {
                2
            } else {
                1
            };
            state = json!({"clock":state["clock"],"version":schema,"accepted":self.accepted});
        }
        state["kind"] = json!(format!("{}_begin", self.prefix()));
        self.cursor
            .offer(self.history, rows.len() as i64)
            .ok_or_else(bad)?;
        state["count"] = json!(rows.len());
        state["id"] = json!(id);
        send(c, &state)?;
        self.outgoing = Some(Outgoing {
            id,
            accepted: self.accepted.clone(),
            revision: rev,
            rows,
        });
        Ok(())
    }
    fn pause(&mut self, gate: &Gate) {
        self.enabled = false;
        self.incoming = None;
        self.outgoing = None;
        if !gate.sync_paused[self.history as usize].swap(true, Ordering::AcqRel) {
            gate.changed();
        }
    }
    fn exchange(&mut self, mut frame: Value, gate: &Arc<Gate>) -> io::Result<Option<Value>> {
        if !self.enabled {
            return Ok(None);
        }
        let prefix = self.prefix();
        let id = frame["id"]
            .as_str()
            .filter(|v| !v.is_empty() && v.len() <= 64)
            .ok_or_else(bad)?
            .to_string();
        let kind = frame["kind"].as_str().ok_or_else(bad)?.to_string();
        let action = kind.split_once('_').map(|v| v.1);
        // As on Android, ignore replies for a retired transfer. In
        // particular a delayed "done" must not take the new snapshot.
        let outgoing = self.outgoing.as_ref().is_some_and(|v| v.id == id);
        let incoming = self.incoming.as_ref().is_some_and(|v| v.id == id);
        match action {
            Some("next" | "done") if !outgoing => return Ok(None),
            Some("row" | "end") if !incoming => return Ok(None),
            Some("error") if id != "store" && !incoming && !outgoing => return Ok(None),
            _ => {}
        }
        let response = match action {
            Some("error") => {
                self.pause(gate);
                return Ok(None);
            }
            Some("begin") if self.enabled && self.incoming.is_none() => {
                let count = frame["count"].as_i64().ok_or_else(bad)?;
                let version = if self.history {
                    1
                } else {
                    frame["version"].as_i64().ok_or_else(bad)?
                };
                self.cursor
                    .begin(self.history, count, version)
                    .ok_or_else(bad)?;
                if !self.history {
                    frame = json!({"clock":frame["clock"],"base":frame["base"]});
                }
                frame["rows"] = json!([]);
                self.incoming = Some(Incoming {
                    id: id.clone(),
                    state: frame,
                });
                json!({"kind":format!("{prefix}_next"),"id":id,"index":0})
            }
            Some("next") => {
                let out = self
                    .outgoing
                    .as_mut()
                    .filter(|v| v.id == id)
                    .ok_or_else(bad)?;
                let index = frame["index"].as_i64().ok_or_else(bad)?;
                if self.cursor.next_row(index).ok_or_else(bad)? {
                    json!({"kind":format!("{prefix}_end"),"id":id})
                } else {
                    let index = index as usize;
                    json!({"kind":format!("{prefix}_row"),"id":id,"index":index,"row":out.rows[index].take()})
                }
            }
            Some("row") => {
                let incoming = self
                    .incoming
                    .as_mut()
                    .filter(|v| v.id == id)
                    .ok_or_else(bad)?;
                let rows = incoming.state["rows"].as_array_mut().ok_or_else(bad)?;
                if !frame["row"].is_object() {
                    return Err(bad());
                }
                let index = frame["index"].as_i64().ok_or_else(bad)?;
                let bytes = frame["row"].to_string().len() as i64;
                self.cursor
                    .receive(index, bytes, mori_sync::MAX_WIRE_BYTES)
                    .ok_or_else(bad)?;
                rows.push(frame["row"].take());
                json!({"kind":format!("{prefix}_next"),"id":id,"index":rows.len()})
            }
            Some("end") => {
                let incoming = self
                    .incoming
                    .take()
                    .filter(|v| v.id == id)
                    .ok_or_else(bad)?;
                self.cursor.finish().ok_or_else(bad)?;
                gate.call(Operation::Push(self.history, incoming.state))?;
                if !self.history || self.accepted.is_none() {
                    self.accepted = Some(id.clone());
                    self.sent = None;
                }
                json!({"kind":format!("{prefix}_done"),"id":id})
            }
            Some("done") => {
                let out = self
                    .outgoing
                    .take()
                    .filter(|v| v.id == id)
                    .ok_or_else(bad)?;
                self.cursor.acknowledge().ok_or_else(bad)?;
                if out.accepted == self.accepted {
                    if !self.history && frame["applied"] != true {
                        // The phone changed after submitting this offer. Wait
                        // for the new one and never acknowledge a stale write.
                        self.accepted = None;
                        self.sent = None;
                    } else {
                        self.sent = Some(out.revision);
                    }
                }
                return Ok(None);
            }
            _ => return Err(bad()),
        };
        Ok(Some(response))
    }
}
// Local health check, like Mori.Native.Ready. A socket opening is not proof
// of sync. Report only a boolean for this process while the active phone
// acknowledges both current snapshots. Never include data, counts or IDs.
struct SyncReady {
    event: windows_sys::Win32::Foundation::HANDLE,
    signaled: bool,
}
impl SyncReady {
    fn new() -> Self {
        let event = if cfg!(test) {
            std::ptr::null_mut()
        } else {
            let name: Vec<_> = format!("Local\\Mori.Native.SyncReady.{}\0", std::process::id())
                .encode_utf16()
                .collect();
            unsafe {
                windows_sys::Win32::System::Threading::CreateEventW(
                    std::ptr::null(),
                    1,
                    0,
                    name.as_ptr(),
                )
            }
        };
        Self {
            event,
            signaled: false,
        }
    }
    fn update(&mut self, ready: bool) {
        if self.event.is_null() || ready == self.signaled {
            return;
        }
        self.signaled = ready;
        unsafe {
            use windows_sys::Win32::System::Threading::{ResetEvent, SetEvent};
            if ready {
                SetEvent(self.event);
            } else {
                ResetEvent(self.event);
            }
        }
    }
}
impl Drop for SyncReady {
    fn drop(&mut self) {
        if !self.event.is_null() {
            self.update(false);
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(self.event);
            }
        }
    }
}
pub(super) fn companion(
    c: &mut Channel,
    gate: &Arc<Gate>,
    hello: &Value,
    client: &control::Client,
) -> io::Result<()> {
    let supported = sync_compatible(hello);
    let version = if supported { SYNC_VERSION } else { 0 };
    let mut todo = Exchange::new(false, supported);
    let mut history = Exchange::new(true, supported);
    let mut acknowledged = SyncReady::new();
    let controls = hello["clipboardVersion"] == 2 && hello["pasteControl"] == 1;
    let mut phone_revision = 0u64;
    let mut published = gate.paste.version();
    let mut ready = json!({"ok":true,"reason":"companion_ready","historyVersion":version,"todoVersion":version,"clipboardVersion":2});
    if controls {
        ready["pasteControl"] = json!(1);
        ready["pasteEpoch"] = json!(published);
        ready["pasteActive"] = json!(live::PasteAccess::enabled_at(published));
    }
    send(c, &ready)?;
    let mut last = Instant::now();
    let mut received = Instant::now();
    let _apartment = gallery::Apartment::new();
    let mut delivery = live::Delivery::new();
    let mut partial = vec![];
    let mut wait = 0;
    while gate.live() {
        let state = gate.paste.version();
        if controls && state != published {
            // Clipboard policy changes leave the authenticated channel,
            // ongoing tasks, transfers and gallery tokens intact.
            delivery = live::Delivery::new();
            published = state;
            send(
                c,
                &json!({"kind":"paste_state","revision":phone_revision,"pasteEpoch":state,
                          "active":live::PasteAccess::enabled_at(state)}),
            )?;
        }
        let notices = gate.notifications.lock().map_err(|_| bad())?.upgrade();
        if let Some(scope) = notices {
            for packet in scope.outgoing() {
                if gate.live() && scope.valid(&packet) {
                    send(c, &packet)?
                }
            }
        }
        let action = gate
            .actions
            .lock()
            .map_err(|_| bad())?
            .as_ref()
            .and_then(|q| q.take());
        if let Some(packet) = action {
            send(c, &packet)?
        }
        let (invitation, expired) = gate.cast.lock().map_err(|_| bad())?.poll();
        if let Some(invitation) = invitation {
            send(c, &invitation)?
        }
        if expired {
            gate.changed()
        }
        let synced = gate.live()
            && todo.confirmed(gate.revs[0].load(Ordering::Acquire))
            && history.confirmed(gate.revs[1].load(Ordering::Acquire));
        acknowledged.update(synced);
        if gate.synced.swap(synced, Ordering::AcqRel) != synced {
            gate.changed();
        }
        todo.pump(c, gate)?;
        history.pump(c, gate)?;
        if let Some(message) = delivery.poll(gate, controls.then_some(published)) {
            send(c, message)?
        }
        let (messages, browsing, invalidated) = gate.gallery.lock().map_err(|_| bad())?.outgoing();
        for v in messages {
            send(c, &v)?;
        }
        if invalidated {
            gate.changed()
        }
        let next = if browsing || gate.paste.active() {
            100
        } else {
            1000
        };
        if wait != next {
            c.get_mut()
                .sock
                .set_read_timeout(Some(Duration::from_millis(next)))?;
            wait = next;
        }
        if received.elapsed() > Duration::from_secs(21) {
            return Err(closed());
        }
        let room = 131072 - partial.len();
        if room == 0 {
            return Err(bad());
        }
        match c.take(room as u64).read_until(b'\n', &mut partial) {
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) =>
            {
                continue
            }
            Err(e) => return Err(e),
            Ok(0) => return Err(closed()),
            _ => {}
        }
        if partial.last() != Some(&b'\n') {
            return Err(bad());
        }
        received = Instant::now();
        let frame: Value = serde_json::from_slice(&partial).map_err(|_| bad())?;
        partial.clear();
        let kind = frame["kind"].as_str().ok_or_else(bad)?.to_owned();
        client.companion_message()?;
        if matches!(kind.as_str(), "mirror_start" | "mirror_cancel")
            && gate.cast.lock().map_err(|_| bad())?.incoming(&frame)
        {
            gate.changed()
        }
        if kind == "paste_permission" {
            if controls {
                if let (Some(revision), Some(enabled)) =
                    (frame["revision"].as_u64(), frame["enabled"].as_bool())
                {
                    if revision > phone_revision && revision <= i64::MAX as u64 {
                        phone_revision = revision;
                        gate.paste.phone(enabled);
                        gate.sequence.store(0, Ordering::Release);
                        gate.changed();
                    }
                }
            }
            continue;
        }
        if kind == "codex_ack" {
            if let Some(scope) = gate.notifications.lock().map_err(|_| bad())?.upgrade() {
                scope.ack(&frame)
            }
            continue;
        }
        if kind == "content_ack" {
            if let Some(q) = gate.actions.lock().map_err(|_| bad())?.as_ref() {
                q.ack(&frame)
            }
            continue;
        }
        if kind == "ping" {
            gate.presence(&frame["phone"])
        }
        if matches!(
            kind.as_str(),
            "library_changed" | "library_result" | "library_invalidated"
        ) {
            gallery::Gallery::deliver(gate, &frame);
        } else if kind.starts_with("history_") || kind.starts_with("todo_") {
            let x = if kind.starts_with("history_") {
                &mut history
            } else {
                &mut todo
            };
            let id = frame["id"].clone();
            match x.exchange(frame, gate) {
                Ok(Some(v)) => send(c, &v)?,
                Ok(None) => {}
                Err(_) => {
                    x.pause(gate);
                    send(c, &json!({"kind":format!("{}_error",x.prefix()),"id":id}))?;
                }
            }
        } else if kind == "clipboard" {
            let status = delivery.accept(gate, &frame, controls.then_some(published));
            send(
                c,
                &json!({"kind":"clipboard_ack","id":frame["id"],"ok":status=="applied","status":status}),
            )?;
        } else if kind == "clipboard_ack" {
            delivery.ack(&frame);
        }
        if kind == "ping" || last.elapsed() >= Duration::from_secs(4) {
            send(c, &json!({"kind":"pong","clipboard":gate.paste.active()}))?;
            last = Instant::now();
        }
    }
    Ok(())
}
fn partial(path: &Path) -> io::Result<fs::File> {
    // This handle can be retired by task deletion, but not used by a
    // second writer or redirected to a different file through a link.
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .share_mode(FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0
        || info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || info.nNumberOfLinks != 1
    {
        return Err(bad());
    }
    Ok(file)
}

fn hashed_prefix(
    file: &mut fs::File,
    mut length: u64,
    buf: &mut [u8],
    gate: &Gate,
    session: u64,
) -> io::Result<Digest> {
    let mut hash = Digest::new().map_err(|_| bad())?;
    while length > 0 {
        if !gate.accepts_attachment(session) {
            return Err(closed());
        }
        let n = length.min(buf.len() as u64) as usize;
        file.read_exact(&mut buf[..n])?;
        hash.add(&buf[..n]).map_err(|_| bad())?;
        length -= n as u64;
    }
    Ok(hash)
}

pub(super) fn blob(c: &mut Channel, gate: &Arc<Gate>) -> io::Result<()> {
    // Capture the authorized control session before reading the request.
    // A reconnect or protocol change must invalidate the entire old stream.
    let session = gate.connection.load(Ordering::Acquire);
    if !gate.accepts_attachment(session) {
        return Err(closed());
    }
    let req = read(c, 4096)?;
    let id = req["id"]
        .as_str()
        .filter(|s| {
            !s.is_empty()
                && s.len() <= 100
                && s.bytes()
                    .all(|x| x.is_ascii_alphanumeric() || x == b'_' || x == b'-')
        })
        .ok_or_else(bad)?
        .to_owned();
    let sha = req["sha"]
        .as_str()
        .filter(|s| s.len() == 64 && s.bytes().all(|x| x.is_ascii_hexdigit()))
        .ok_or_else(bad)?
        .to_owned();
    let current = || gate.call(Operation::Blob(id.clone(), sha.clone(), None, session));
    let info = current()?;
    let size = info["size"]
        .as_u64()
        .filter(|v| *v <= 1 << 30)
        .ok_or_else(bad)?;
    let path = PathBuf::from(info["path"].as_str().ok_or_else(bad)?);
    let have = info["have"] == true;
    send(c, &json!({"ok":true,"size":size,"sha":sha,"have":have}))?;
    let action = read(c, 4096)?;
    if !gate.accepts_attachment(session) {
        return Err(closed());
    }
    let mode = action["mode"].as_str();
    if mode != Some("confirm") {
        gate.attachment_receipt(&id, &sha, false, session)
    }
    match mode {
        Some("missing") => {}
        Some("confirm") if have => {
            if current()?["have"] != true {
                return Err(bad());
            }
        }
        Some("upload") if !have => {
            let _writer = gate.blob_writer.try_lock().map_err(|_| bad())?;
            let dir = path.parent().ok_or_else(bad)?;
            documents::safe_dir(dir).map_err(|_| bad())?;
            let tmp = path.with_extension("blob.part");
            let mut file = partial(&tmp)?;
            let length = file.metadata()?.len();
            let offered = if length <= size { length } else { 0 };
            let mut buf = vec![0u8; 65536];
            let mut hash = hashed_prefix(&mut file, offered, &mut buf, gate, session)?;
            let prefix = if offered == 0 {
                String::new()
            } else {
                hash.prefix().map_err(|_| bad())?.to_ascii_lowercase()
            };
            send(c, &json!({"ok":true,"offset":offered,"prefix":prefix}))?;
            let offset = read(c, 4096)?["offset"]
                .as_u64()
                .filter(|&n| n == 0 || n == offered)
                .ok_or_else(bad)?;
            if !gate.accepts_attachment(session) {
                return Err(closed());
            }
            if offset != offered {
                hash = Digest::new().map_err(|_| bad())?;
                file.seek(SeekFrom::Start(0))?;
            }
            file.set_len(offset)?;
            send(c, &json!({"ok":true,"offset":offset}))?;
            let mut left = size - offset;
            while left > 0 {
                if !gate.accepts_attachment(session) {
                    return Err(closed());
                }
                let amount = left.min(buf.len() as u64) as usize;
                let n = c.read(&mut buf[..amount])?;
                if n == 0 {
                    return Err(closed());
                }
                file.write_all(&buf[..n])?;
                hash.add(&buf[..n]).map_err(|_| bad())?;
                left -= n as u64;
            }
            if !hash.finish().map_err(|_| bad())?.eq_ignore_ascii_case(&sha) {
                file.set_len(0)?;
                return Err(bad());
            }
            file.sync_all()?;
            drop(file);
            gate.call(Operation::Blob(id.clone(), sha.clone(), Some(tmp), session))?;
        }
        Some("download") if have => {
            if !documents::regular(&path) {
                return Err(bad());
            }
            let mut file = fs::File::open(&path)?;
            if file.metadata()?.len() != size {
                return Err(bad());
            }
            let offered = action["offset"]
                .as_u64()
                .filter(|&n| n <= size)
                .ok_or_else(bad)?;
            let mut buf = vec![0u8; 65536];
            let mut offset = 0;
            if offered > 0 {
                if let Some(prefix) = action["prefix"].as_str().filter(|s| s.len() == 64) {
                    let digest = hashed_prefix(&mut file, offered, &mut buf, gate, session)?
                        .finish()
                        .map_err(|_| bad())?;
                    if digest.eq_ignore_ascii_case(prefix) {
                        offset = offered;
                    }
                }
            }
            file.seek(SeekFrom::Start(offset))?;
            send(c, &json!({"ok":true,"offset":offset}))?;
            let mut left = size - offset;
            while left > 0 {
                if !gate.accepts_attachment(session) {
                    return Err(closed());
                }
                let n = left.min(65536) as usize;
                file.read_exact(&mut buf[..n])?;
                c.get_mut().write_all(&buf[..n])?;
                left -= n as u64;
            }
            c.get_mut().flush()?;
            if read(c, 4096)?["saved"] != true {
                return Err(bad());
            }
            if current()?["have"] != true {
                return Err(bad());
            }
        }
        _ => return Err(bad()),
    }
    if mode != Some("missing") {
        gate.attachment_receipt(&id, &sha, true, session)
    }
    send(c, &json!({"ok":true}))
}
