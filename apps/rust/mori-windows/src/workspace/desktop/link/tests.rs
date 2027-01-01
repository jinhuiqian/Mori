//! An isolated TLS peer speaking the messages sent by Android CompanionLink.
//! Never use production identity, network interfaces, profiles or clipboard.
use super::*;
mod desktop;
use crate::workspace::desktop::store::upgrade_fixture::remove_checkpoint;
use rustls::{ClientConfig, ClientConnection, RootCertStore};
use std::fs;
type Peer = BufReader<StreamOwned<ClientConnection, TcpStream>>;
fn connect(server: &Standby, kind: &str, valid: bool) -> Peer {
    request(server, json!({"kind":kind}), valid)
}
fn request(server: &Standby, mut envelope: Value, valid: bool) -> Peer {
    let mut roots = RootCertStore::empty();
    roots
        .add(CertificateDer::from(server.cert.clone()))
        .unwrap();
    let cfg =
        ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
    let client = ClientConnection::new(Arc::new(cfg), "mori.local".try_into().unwrap()).unwrap();
    let tcp = TcpStream::connect(server.addr).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(6))).unwrap();
    let mut peer = BufReader::new(StreamOwned::new(client, tcp));
    let token = if valid {
        server.token.as_str()
    } else {
        "wrong"
    };
    envelope["version"] = json!(1);
    envelope["token"] = json!(token);
    put(&mut peer, envelope);
    peer
}
#[track_caller]
fn put(p: &mut Peer, v: Value) {
    let mut raw = v.to_string();
    raw.push('\n');
    p.get_mut().write_all(raw.as_bytes()).unwrap();
    p.get_mut().flush().unwrap();
}
#[track_caller]
fn get(p: &mut Peer) -> Value {
    let mut s = String::new();
    p.read_line(&mut s).unwrap();
    serde_json::from_str(&s).unwrap()
}
fn next(w: &Worker) -> Reply {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        if let Some(r) = w.receive() {
            return r.unwrap();
        }
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(5))
    }
}
fn drain(p: &mut Peer, begin: Value) -> Vec<Value> {
    let kind = begin["kind"].as_str().unwrap().split('_').next().unwrap();
    let id = &begin["id"];
    let mut rows = vec![];
    loop {
        put(
            p,
            json!({"kind":format!("{kind}_next"),"id":id,"index":rows.len()}),
        );
        let v = get(p);
        assert_eq!(&v["id"], id);
        if v["kind"] == format!("{kind}_end") {
            break;
        }
        assert_eq!(v["index"], rows.len());
        rows.push(v["row"].clone())
    }
    put(
        p,
        json!({"kind":format!("{kind}_done"),"id":id,"applied":true}),
    );
    rows
}
fn receive(p: &mut Peer, header: Value, rows: Vec<Value>) {
    let prefix = header["kind"]
        .as_str()
        .unwrap()
        .split('_')
        .next()
        .unwrap()
        .to_owned();
    let id = header["id"].clone();
    put(p, header);
    for (index, row) in rows.into_iter().enumerate() {
        let reply = get(p);
        assert_eq!(reply["index"], index);
        put(
            p,
            json!({"kind":format!("{prefix}_row"),"index":index,"id":id,"row":row}),
        );
    }
    assert_eq!(get(p)["kind"], format!("{prefix}_next"));
    put(p, json!({"kind":format!("{prefix}_end"),"id":id}));
    assert_eq!(get(p)["kind"], format!("{prefix}_done"));
}
// JVM integration owns stdin/stdout for this test only. The production
// binary has no test command, loopback listener or credential output.
#[test]
#[ignore = "requires the Android JVM transport client"]
fn android_jvm_peer() {
    use std::io::{Read, Write};
    assert_eq!(std::env::var("MORI_TEST_JVM_LOOPBACK").as_deref(), Ok("1"));
    struct Fixture(std::path::PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            // Only the unique temp directory just created by this test.
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let root = std::env::temp_dir().join(format!("mori-jvm-{}", draft::id().unwrap()));
    fs::create_dir(&root).unwrap();
    let _fixture = Fixture(root.clone());
    if std::env::var_os("MORI_TEST_IMPORTED_IDENTITY").is_some() {
        let (sealed, pin) = legacy::fixture();
        legacy::Pairing::read(&sealed)
            .unwrap()
            .install(&root, &"A".repeat(64))
            .unwrap();
        let mut identity = Identity::load(&root).unwrap();
        assert_eq!(identity.port, 32641);
        assert_eq!(digest(&identity.cert).unwrap().to_ascii_uppercase(), pin);
        // The fixture must never listen on the production port.
        identity.port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        identity.save(&root).unwrap();
    }
    let worker = Worker::start(0, root.clone()).unwrap();
    let Reply::Loaded(snapshot) = next(&worker) else {
        panic!("temporary profile")
    };
    let source = root.join(format!("{}_v12.xlsx", "清单".repeat(65)));
    let payload = (0..131101).map(|i| (i % 251) as u8).collect::<Vec<_>>();
    fs::write(&source, payload).unwrap();
    assert!(worker.send(Command::Start(Ipv4Addr::LOCALHOST)));
    let Reply::Started(server) = next(&worker) else {
        panic!("loopback socket")
    };
    server.confirm_fixture();
    assert!(server.addr.ip().is_loopback());
    snapshot.transfers.prepare(&source).unwrap();
    // The Android parser validates LAN syntax, then the test explicitly
    // substitutes 127.0.0.1 before it opens any connection.
    println!(
        "MORI_PAIR mori://pair?host=192.168.1.2&port={}&pin={}&token={}",
        server.addr.port(),
        server.pin,
        server.token
    );
    std::io::stdout().flush().unwrap();
    let _ = std::io::stdin().read(&mut [0u8; 1]);
}
#[test]
fn file_transfer_resumes_without_overwriting_originals() {
    let root = std::env::temp_dir().join(format!("mori-files-{}", draft::id().unwrap()));
    let w = Worker::start(0, root.clone()).unwrap();
    let Reply::Loaded(v) = next(&w) else {
        panic!("profile")
    };
    let hub = v.transfers;
    assert!(w.send(Command::Start(Ipv4Addr::LOCALHOST)));
    let Reply::Started(server) = next(&w) else {
        panic!("listen")
    };
    server.confirm_fixture();
    // A mobile client on the previous document protocol must still be
    // able to send, receive and resume files on its authorized channel.
    let mut companion = connect(&server, "companion_watch", true);
    put(
        &mut companion,
        json!({"kind":"hello","historyVersion":1,"todoVersion":1}),
    );
    let reply = get(&mut companion);
    assert_eq!(reply["reason"], "companion_ready");
    assert_eq!(reply["historyVersion"], 0);
    assert_eq!(reply["todoVersion"], 0);
    assert!(server.update_required());
    let src = root.join("report.txt");
    fs::write(&src, b"report").unwrap();
    hub.enqueue(vec![src.clone()]).unwrap();
    let mut watch = connect(&server, "update_watch", true);
    let offer = loop {
        let v = get(&mut watch);
        if let Some(row) = v["files"].get(0) {
            break row.clone();
        }
    };
    fs::write(&src, b"changed").unwrap();
    let first = &offer["id"];
    let sha = digest(b"report").unwrap().to_ascii_uppercase();
    let mut failed = request(
        &server,
        json!({"kind":"file_result","transferId":first,"sha256":sha,"success":false,"error":"file_space"}),
        true,
    );
    assert_eq!(get(&mut failed)["reason"], "file_confirmed");
    let retry = || {
        request(
            &server,
            json!({"kind":"file_retry","transferId":first,"sha256":sha}),
            true,
        )
    };
    let again = get(&mut retry());
    assert_eq!(again["reason"], "file_requeued");
    let id = &again["transferId"];
    assert!(id.is_string() && id != first);
    assert_eq!(&get(&mut retry())["transferId"], id);
    let mut update = connect(&server, "update_watch", true);
    let renewed = get(&mut update);
    assert_eq!(&renewed["files"][0]["retryOf"], first);
    assert_eq!(&renewed["files"][0]["id"], id);
    drop(update);
    let mut late = request(
        &server,
        json!({"kind":"file_result","transferId":first,"sha256":sha,"success":false,"error":"file_cancelled"}),
        true,
    );
    assert_eq!(get(&mut late)["reason"], "file_missing");
    assert_eq!(offer["sha256"], sha);
    let mut p = request(
        &server,
        json!({"kind":"file_fetch","transferId":id,"offset":3,"prefixSha256":"mismatch"}),
        true,
    );
    assert_eq!(get(&mut p)["reason"], "file_prefix");
    let mut p = request(
        &server,
        json!({"kind":"file_fetch","transferId":id,"offset":3,"prefixSha256":digest(b"rep").unwrap()}),
        true,
    );
    assert_eq!(get(&mut p)["reason"], "file_download");
    let mut bytes = [0; 3];
    p.read_exact(&mut bytes).unwrap();
    assert_eq!(&bytes, b"ort");
    let mut ack = request(
        &server,
        json!({"kind":"file_result","transferId":id,"sha256":sha,"success":true}),
        true,
    );
    assert_eq!(get(&mut ack)["reason"], "file_confirmed");
    let dir = root.join("transfers/Received");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("report.txt"), "original").unwrap();
    let key = draft::id().unwrap();
    let upload = |name: &str| {
        request(
            &server,
            json!({"kind":"file_send","file":{"name":name,"size":6,"sha256":sha,"id":key}}),
            true,
        )
    };
    let mut rejected = upload("../other");
    assert_eq!(get(&mut rejected)["reason"], "file_invalid");
    let mut stream = upload("report.txt");
    assert_eq!(get(&mut stream)["reason"], "file_ready");
    stream.get_mut().write_all(b"rep").unwrap();
    stream.get_mut().flush().unwrap();
    drop(stream);
    let chosen = root.join("手机相册");
    fs::create_dir(&chosen).unwrap();
    hub.set_inbox(Some(chosen.clone())).unwrap();
    assert_eq!(
        files::Hub::load(&root).unwrap().inbox_path().unwrap(),
        chosen
    );
    let mut stream = upload("report.txt");
    let ready = get(&mut stream);
    assert_eq!(ready["offset"], 3);
    assert_eq!(
        ready["prefixSha256"],
        digest(b"rep").unwrap().to_ascii_uppercase()
    );
    stream.get_mut().write_all(b"ort").unwrap();
    stream.get_mut().flush().unwrap();
    let done = get(&mut stream);
    assert_eq!(done["reason"], "file_saved");
    assert_eq!(done["name"], "report (1).txt");
    assert_eq!(fs::read(dir.join("report.txt")).unwrap(), b"original");
    assert_eq!(fs::read(dir.join("report (1).txt")).unwrap(), b"report");
    let mut dup = upload("report.txt");
    assert_eq!(get(&mut dup)["duplicate"], true);
    let cancel = |wire: &str, hash: &str| {
        let mut stream = request(
            &server,
            json!({"kind":"file_cancel","transferId":wire,"sha256":hash}),
            true,
        );
        get(&mut stream)
    };
    assert_eq!(
        cancel(&draft::id().unwrap(), &sha)["reason"],
        "file_missing"
    );
    assert_eq!(cancel(&key, &"0".repeat(64))["reason"], "file_conflict");
    let committed = cancel(&key, &sha);
    assert_eq!(committed["reason"], "file_saved");
    assert_eq!(committed["size"], 6);
    assert_eq!(committed["sha256"], sha);
    assert_eq!(fs::read(dir.join("report (1).txt")).unwrap(), b"report");
    let pending = draft::id().unwrap();
    let mut partial = request(
        &server,
        json!({"kind":"file_send","file":{
        "name":"尚未保存.txt","size":6,"sha256":sha,"id":pending}}),
        true,
    );
    assert_eq!(get(&mut partial)["reason"], "file_ready");
    assert_eq!(cancel(&pending, &sha)["reason"], "file_cancelled");
    // An idle peer must be released by cancellation without sending more bytes.
    partial
        .get_mut()
        .sock
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    match std::io::Read::read(&mut partial, &mut [0u8]) {
        Ok(0) => {}
        Err(e)
            if !matches!(
                e.kind(),
                io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
            ) => {}
        other => panic!("cancelled file stream remained active: {other:?}"),
    }
    drop(partial);
    assert_eq!(cancel(&pending, &sha)["reason"], "file_cancelled");
    assert!(!chosen.join("尚未保存.txt").exists());
    let jpg = STANDARD.decode(gallery::SAMPLE).unwrap();
    let camera_key = draft::id().unwrap();
    let prior_receipts = hub.inbox_generation();
    let mut camera = request(
        &server,
        json!({"kind":"file_send","file":{"name":"shot.jpg","camera":true,"size":jpg.len(),"sha256":digest(&jpg).unwrap(),"id":camera_key}}),
        true,
    );
    assert_eq!(get(&mut camera)["reason"], "file_ready");
    assert_eq!(hub.inbox_generation(), prior_receipts);
    camera.get_mut().write_all(&jpg).unwrap();
    camera.get_mut().flush().unwrap();
    assert_eq!(get(&mut camera)["reason"], "file_saved");
    assert_eq!(hub.inbox_generation(), prior_receipts + 1);
    assert_eq!(fs::read(chosen.join("shot.jpg")).unwrap(), jpg);
    let incoming = hub.activity(Some(("工作手机", 0))).unwrap().unwrap();
    let file = incoming.details.unwrap();
    assert!(file.preview && !file.cancel);
    assert_eq!(String::from_utf16_lossy(&file.filename), "shot.jpg");
    let ticket = incoming.state.ticket();
    let selected = hub.activity_target(ticket, true).unwrap();
    assert!(selected.inbound && selected.preview);
    let preview_key = selected.key;
    assert!(hub.preview_request(&format!("{preview_key:032x}")).is_ok());
    assert!(hub.take_shelf_change());
    assert!(
        !hub.take_shelf_change(),
        "a burst must not keep an idle shelf repainting"
    );
    hub.set_inbox(None).unwrap();
    assert_eq!(hub.inbox_path().unwrap(), dir);
    let reloaded = files::Hub::load(&root).unwrap();
    let recorded: u64 = reloaded
        .received()
        .unwrap()
        .iter()
        .map(|(_, p, _)| fs::metadata(p).unwrap().len())
        .sum();
    assert_eq!(recorded, 6 + jpg.len() as u64);
    // The active location also contains the pre-existing "original", while
    // the earlier camera receipt still lives in the previous destination.
    let Some(files::Display::Storage(report)) = reloaded
        .operate(files::Operation::Storage(files::storage::Request {
            active: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
            clear: None,
        }))
        .unwrap()
    else {
        panic!("missing storage totals")
    };
    assert_eq!(report.result.unwrap().totals, [14, 6, 0]);
    let shelf: Value =
        serde_json::from_slice(&fs::read(root.join("drop-shelf.json")).unwrap()).unwrap();
    assert_eq!(shelf["columns"][1]["items"][0]["managed"], false);
    let export = root.join("export.txt");
    hub.operate(files::Operation::Save(key.clone(), export.clone().into()))
        .unwrap();
    assert_eq!(fs::read(&export).unwrap(), b"report");
    assert!(hub
        .operate(files::Operation::Save(key.clone(), export.into()))
        .is_err());
    assert!(
        matches!(hub.preview_request(&key).unwrap().read(0).unwrap(),crate::workspace::desktop::documents::Content::Text{value,..} if value.as_ref()=="report")
    );
    drop(watch);
    drop(companion);
    drop(server);
    drop(w);
    assert!(files::Hub::load(&root).is_ok());
    let staged = root.join("transfers/Sent").join(first.as_str().unwrap());
    for path in [
        src,
        dir.join("report.txt"),
        dir.join("report (1).txt"),
        chosen.join("shot.jpg"),
        root.join("transfers/destination.bin"),
        root.join("export.txt"),
        root.join("drop-shelf.json"),
        staged.join("report.txt"),
        root.join("workspace.lock"),
        root.join("transfers/index.bin"),
        root.join("companion.bin"),
    ] {
        fs::remove_file(path).unwrap()
    }
    remove_checkpoint(&root, None);
    for path in [
        staged,
        chosen,
        dir,
        root.join("transfers/Sent"),
        root.join("transfers"),
        root.join("todo"),
        root,
    ] {
        fs::remove_dir(path).unwrap()
    }
}
#[test]
#[ignore = "requires Mori's synthetic silent recording"]
fn remote_video_uses_the_authenticated_range_channel_without_writing_a_clip() {
    let bytes = fs::read(std::env::var_os("MORI_SILENT_FIXTURE").unwrap()).unwrap();
    let root = std::env::temp_dir().join(format!("mori-stream-{}", draft::id().unwrap()));
    let worker = Worker::start(0, root.clone()).unwrap();
    next(&worker);
    assert!(worker.send(Command::Start(Ipv4Addr::LOCALHOST)));
    let Reply::Started(server) = next(&worker) else {
        panic!()
    };
    server.confirm_fixture();
    let mut phone = connect(&server, "companion_watch", true);
    put(&mut phone, json!({"kind":"hello","library":true}));
    assert_eq!(get(&mut phone)["reason"], "companion_ready");
    server.gallery().unwrap().select(gallery::Pick::Show);
    assert_eq!(get(&mut phone)["kind"], "library_watch");
    let query = get(&mut phone);
    put(
        &mut phone,
        json!({"kind":"library_result","ok":true,"id":query["id"],"revision":3,
        "entries":[{"id":"clip","name":"手机测试.mp4","mime":"video/mp4","size":bytes.len(),"sizeKnown":true}]}),
    );
    put(&mut phone, json!({"kind":"ping"}));
    assert_eq!(get(&mut phone)["kind"], "pong");
    let source = {
        let mut g = server.gallery().unwrap();
        let epoch = g.epoch();
        g.select(gallery::Pick::Item(epoch, 0));
        assert!(g.original_path().is_none());
        g.visual().unwrap().stream.unwrap()
    };
    let mut rendered = inspector::test_phone_movie(source.clone());
    let open = get(&mut phone);
    assert_eq!(open["kind"], "library_media_open");
    assert_eq!(open["item"], "clip");
    let mut media = request(
        &server,
        json!({"kind":"library_media","id":open["id"]}),
        true,
    );
    let span = get(&mut media);
    assert_eq!(span["size"], bytes.len());
    let start = span["offset"].as_u64().unwrap() as usize;
    let n = span["count"].as_u64().unwrap() as usize;
    assert_eq!((start, n), (0, bytes.len()));
    put(&mut media, json!({"ok":true,"count":n}));
    media.get_mut().write_all(&bytes[start..start + n]).unwrap();
    media.get_mut().flush().unwrap();
    let until = Instant::now() + Duration::from_secs(7);
    while !rendered() {
        assert!(Instant::now() < until);
        thread::sleep(Duration::from_millis(5));
    }
    assert!(server.gallery().unwrap().original_path().is_none());
    put(&mut phone, json!({"kind":"library_invalidated"}));
    put(&mut phone, json!({"kind":"ping"}));
    let until = Instant::now() + Duration::from_secs(3);
    while source.live() {
        assert!(Instant::now() < until);
        thread::sleep(Duration::from_millis(8));
    }
    assert!(source.read_at(0, &mut [0; 8]).is_err());
    drop(rendered);
    drop(media);
    drop(phone);
    drop(server);
    drop(worker);
    for name in ["companion.bin", "workspace.lock"] {
        fs::remove_file(root.join(name)).unwrap();
    }
    fs::remove_dir(root.join("todo")).unwrap();
    remove_checkpoint(&root, None);
    fs::remove_dir(root).unwrap();
}
#[test]
fn phone_original_is_one_use_and_discarded_on_exit() {
    let root = std::env::temp_dir().join(format!("mori-gallery-{}", draft::id().unwrap()));
    let w = Worker::start(0, root.clone()).unwrap();
    next(&w);
    w.send(Command::Start(Ipv4Addr::LOCALHOST));
    let Reply::Started(server) = next(&w) else {
        panic!("listener")
    };
    server.confirm_fixture();
    let mut phone = connect(&server, "companion_watch", true);
    put(&mut phone, json!({"kind":"hello","library":true}));
    assert_eq!(get(&mut phone)["reason"], "companion_ready");
    server.gallery().unwrap().select(gallery::Pick::Show);
    assert_eq!(get(&mut phone)["kind"], "library_watch");
    let list = get(&mut phone);
    put(
        &mut phone,
        json!({"kind":"library_result","id":list["id"],"ok":true,"entries":[{"id":"grant","name":"report.txt","size":6,"sizeKnown":true,"mime":"text/plain"}]}),
    );
    put(&mut phone, json!({"kind":"ping"}));
    assert_eq!(get(&mut phone)["kind"], "pong");
    {
        let mut g = server.gallery().unwrap();
        let epoch = g.test_epoch();
        g.select(gallery::Pick::Item(epoch, 0));
        g.select(gallery::Pick::Original);
    }
    let open = get(&mut phone);
    assert_eq!(open["kind"], "library_media_open");
    assert_eq!(open["item"], "grant");
    let mut stream = request(
        &server,
        json!({"kind":"library_media","id":open["id"]}),
        true,
    );
    let info = get(&mut stream);
    assert_eq!(info["count"], 6);
    put(&mut stream, json!({"ok":true,"count":6}));
    stream.get_mut().write_all(b"sample").unwrap();
    stream.get_mut().flush().unwrap();
    let until = Instant::now() + Duration::from_secs(3);
    let path = loop {
        if let Some(path) = server.gallery().unwrap().original_path() {
            break path;
        }
        assert!(Instant::now() < until);
        thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(fs::read(&path).unwrap(), b"sample");
    let epoch = {
        let mut g = server.gallery().unwrap();
        g.select(gallery::Pick::Back);
        let epoch = g.epoch();
        assert!(g.begin_export(epoch, Some(0), Some(42)));
        epoch
    };
    assert!(!path.exists());
    let open = get(&mut phone);
    assert_eq!(open["item"], "grant");
    let mut again = request(
        &server,
        json!({"kind":"library_media","id":open["id"]}),
        true,
    );
    assert_eq!(get(&mut again)["size"], 6);
    put(&mut again, json!({"ok":true,"count":6}));
    again.get_mut().write_all(b"sample").unwrap();
    again.get_mut().flush().unwrap();
    let until = Instant::now() + Duration::from_secs(3);
    let bundle = loop {
        if let Some(bundle) = server.gallery().unwrap().take_export() {
            break bundle;
        }
        assert!(Instant::now() < until);
        thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(
        (
            bundle.epoch,
            bundle.copy.map(|v| v.sequence),
            bundle.files.len()
        ),
        (epoch, Some(42), 1)
    );
    assert!(server.gallery().unwrap().take_export().is_none());
    let held = bundle.files[0].path.clone();
    assert_eq!(fs::read(&held).unwrap(), b"sample");
    server.gallery().unwrap().close();
    drop(bundle);
    drop(again);
    assert!(!held.exists());
    drop(stream);
    drop(phone);
    drop(server);
    drop(w);
    for file in ["companion.bin", "workspace.lock"] {
        fs::remove_file(root.join(file)).unwrap()
    }
    fs::remove_dir(root.join("todo")).unwrap();
    remove_checkpoint(&root, None);
    fs::remove_dir(root).unwrap();
}
#[test]
fn paired_notifications_and_private_receipts_are_scoped() {
    let root = std::env::temp_dir().join(format!("mori-receipts-{}", draft::id().unwrap()));
    let worker = Worker::start(0, root.clone()).unwrap();
    next(&worker);
    worker.send(Command::Start(Ipv4Addr::LOCALHOST));
    let Reply::Started(server) = next(&worker) else {
        panic!("listener")
    };
    server.confirm_fixture();
    let incoming = json!({"kind":"otp","id":"synthetic","code":"123456","source":"模拟","test":true,"sentAt":planner::now()});
    assert_eq!(
        get(&mut request(&server, incoming.clone(), false))["reason"],
        "unauthorized"
    );
    assert!(server.next_notice().is_none());
    assert_eq!(
        get(&mut request(&server, incoming.clone(), true))["reason"],
        "accepted"
    );
    assert_eq!(
        get(&mut request(&server, incoming, true))["reason"],
        "duplicate"
    );
    let receipt = server.next_notice().unwrap();
    assert!(receipt.live() && server.next_notice().is_none());
    let mut monitor = notifications::Monitor::default();
    monitor.sync(0, "fixture", Some(&server), None);
    monitor.fixture();
    let mut phone = connect(&server, "companion_watch", true);
    put(&mut phone, json!({"kind":"hello"}));
    assert_eq!(get(&mut phone)["reason"], "companion_ready");
    let packet = get(&mut phone);
    assert_eq!(packet["kind"], "codex_notice");
    assert_eq!(packet["id"].as_str().unwrap().len(), 64);
    assert_eq!(packet["title"], "Codex 任务完成");
    put(
        &mut phone,
        json!({"kind":"codex_ack","id":packet["id"],"status":"shown"}),
    );
    put(&mut phone, json!({"kind":"ping"}));
    assert_eq!(get(&mut phone)["kind"], "pong");
    assert_eq!(monitor.view().delivery, "手机已显示 Codex 通知");
    monitor.sync(0, "switched", None, None);
    assert!(monitor.view().delivery.is_empty());
    drop(phone);
    drop(server);
    drop(worker);
    assert!(!receipt.live());
    for name in ["workspace.lock", "companion.bin"] {
        fs::remove_file(root.join(name)).unwrap()
    }
    fs::remove_dir(root.join("todo")).unwrap();
    remove_checkpoint(&root, None);
    fs::remove_dir(root).unwrap();
}
#[test]
fn companion_handoff_keeps_live_channels_and_retires_only_a_quiet_owner() {
    let root = std::env::temp_dir().join(format!("mori-watch-swap-{}", draft::id().unwrap()));
    let w = Worker::start(0, root.clone()).unwrap();
    next(&w);
    w.send(Command::Start(Ipv4Addr::LOCALHOST));
    let Reply::Started(server) = next(&w) else {
        panic!("listener")
    };
    server.confirm_fixture();
    let mut live = connect(&server, "companion_watch", true);
    put(&mut live, json!({"kind":"hello","contentActions":true}));
    assert_eq!(get(&mut live)["reason"], "companion_ready");
    let old = server.connection().unwrap();
    let mut duplicate = connect(&server, "companion_watch", true);
    put(&mut duplicate, json!({"kind":"hello"}));
    assert!(server.control.waiting_for_companion());
    put(&mut live, json!({"kind":"ping"}));
    assert_eq!(get(&mut live)["kind"], "pong");
    let closed = |peer: &mut Peer| {
        let mut s = String::new();
        match peer.read_line(&mut s) {
            Err(e) => assert!(!matches!(
                e.kind(),
                io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
            )),
            Ok(n) => assert_eq!(n, 0),
        }
    };
    closed(&mut duplicate);
    assert_eq!(server.connection(), Some(old));
    let mut watch = connect(&server, "device_watch", true);
    assert_eq!(get(&mut watch)["selected"], true);
    server.control.simulate_missed_heartbeat();
    let mut invalid = connect(&server, "companion_watch", false);
    assert_eq!(get(&mut invalid)["ok"], false);
    assert_eq!(server.connection(), Some(old));
    let mut new = connect(&server, "companion_watch", true);
    put(
        &mut new,
        json!({"kind":"hello","phone":{"model":"测试手机","batteryPercent":62}}),
    );
    let begin = Instant::now();
    assert_eq!(get(&mut new)["reason"], "companion_ready");
    let new_id = server.connection().unwrap();
    assert_ne!(new_id, old);
    closed(&mut live);
    assert!(!server.permits_live());
    assert!(server.action_target().is_none());
    server.gate.attachment_receipt("old", "old", true, old);
    assert!(!server.attachment_saved("old", "old"));
    put(&mut new, json!({"kind":"ping"}));
    assert_eq!(get(&mut new)["kind"], "pong");
    assert_eq!(server.connection(), Some(new_id));
    println!(
        "quiet companion replaced and replied in {} ms",
        begin.elapsed().as_millis()
    );
    drop(new);
    drop(live);
    drop(watch);
    drop(server);
    drop(w);
    for name in ["workspace.lock", "companion.bin"] {
        fs::remove_file(root.join(name)).unwrap()
    }
    fs::remove_dir(root.join("todo")).unwrap();
    remove_checkpoint(&root, None);
    fs::remove_dir(root).unwrap();
}
#[test]
fn content_action_needs_matching_ack_and_connection() {
    let root = std::env::temp_dir().join(format!("mori-action-{}", draft::id().unwrap()));
    let w = Worker::start(0, root.clone()).unwrap();
    next(&w);
    w.send(Command::Start(Ipv4Addr::LOCALHOST));
    let Reply::Started(server) = next(&w) else {
        panic!("listener")
    };
    server.confirm_fixture();
    let mut phone = connect(&server, "companion_watch", true);
    put(&mut phone, json!({"kind":"hello","contentActions":true}));
    assert_eq!(get(&mut phone)["reason"], "companion_ready");
    let target = server.action_target().unwrap();
    let enabled = || Arc::new(AtomicBool::new(true));
    for bad in [
        "file:///C:/temp/secret",
        "https://user:password@example.org",
        "http://x\nhttps://y",
        "https://",
        "https://test/%ag",
    ] {
        assert!(!target.inspect(bad));
    }
    let url = "https://example.org/notes?id=42";
    assert!(target.inspect(url));
    assert!(target
        .notify("https://example.org/other", enabled(), enabled())
        .is_err());
    let action = target.clone();
    let result = thread::spawn(move || action.notify(url, enabled(), enabled()));
    let frame = get(&mut phone);
    assert_eq!(frame["kind"], "content_action");
    assert_eq!(frame["value"], url);
    assert_eq!(frame["action"], "web");
    put(
        &mut phone,
        json!({"kind":"content_ack","id":"stale","status":"disabled"}),
    );
    put(
        &mut phone,
        json!({"kind":"content_ack","id":frame["id"],"status":"shown"}),
    );
    result.join().unwrap().unwrap();
    drop(phone);
    let until = Instant::now() + Duration::from_secs(3);
    while server.connected() {
        assert!(Instant::now() < until);
        thread::sleep(Duration::from_millis(10));
    }
    assert!(target.notify(url, enabled(), enabled()).is_err());
    drop(server);
    drop(w);
    for name in ["workspace.lock", "companion.bin"] {
        fs::remove_file(root.join(name)).unwrap()
    }
    fs::remove_dir(root.join("todo")).unwrap();
    remove_checkpoint(&root, None);
    fs::remove_dir(root).unwrap();
}
#[test]
fn mirror_requires_one_invitation_per_companion_and_an_audio_ticket() {
    let root = std::env::temp_dir().join(format!("mori-guest-{}", draft::id().unwrap()));
    let w = Worker::start(0, root.clone()).unwrap();
    next(&w);
    w.send(Command::Start(Ipv4Addr::LOCALHOST));
    let Reply::Started(server) = next(&w) else {
        panic!("listener")
    };
    server.confirm_fixture();
    let mut phone = connect(&server, "companion_watch", true);
    put(&mut phone, json!({"kind":"hello"}));
    assert_eq!(get(&mut phone)["reason"], "companion_ready");
    let mut uninvited = connect(&server, "screen_stream_v2", true);
    assert_eq!(get(&mut uninvited)["reason"], "mirror_invite_required");
    let first = draft::id().unwrap();
    put(
        &mut phone,
        json!({"kind":"mirror_start","request":first,"at":planner::now()}),
    );
    put(&mut phone, json!({"kind":"ping"}));
    assert_eq!(get(&mut phone)["kind"], "pong");
    let (session, key) = server.mirror_prompt().unwrap();
    assert_eq!(key, first);
    server.respond_mirror(session, &key, false);
    let denied = get(&mut phone);
    assert_eq!(denied["kind"], "mirror_cancelled");
    assert_eq!(denied["reason"], "declined");
    assert_eq!(denied["request"], first);
    assert!(server.mirror_prompt().is_none());
    let ticket = draft::id().unwrap();
    put(
        &mut phone,
        json!({"kind":"mirror_start","request":ticket,"at":planner::now()}),
    );
    put(&mut phone, json!({"kind":"ping"}));
    assert_eq!(get(&mut phone)["kind"], "pong");
    let (connection, key) = server.mirror_prompt().unwrap();
    assert_eq!(key, ticket);
    server.respond_mirror(connection.wrapping_add(1), &ticket, true);
    assert_eq!(server.mirror_label(), "接受投屏");
    server.respond_mirror(connection, "old", true);
    assert_eq!(server.mirror_label(), "接受投屏");
    server.respond_mirror(connection, &ticket, true);
    assert_eq!(get(&mut phone)["request"], ticket);
    let mut video = connect(&server, "screen_stream_v2", true);
    let header = get(&mut video);
    assert_eq!(header["reason"], "video_ready");
    let mut duplicate = connect(&server, "screen_stream_v2", true);
    assert_eq!(get(&mut duplicate)["ok"], false);
    let mut wrong = connect(&server, "audio_stream_v1", true);
    put(
        &mut wrong,
        json!({"session":"wrong","rate":48000,"channels":2,"bits":16,"clockBase":123}),
    );
    assert_eq!(get(&mut wrong)["reason"], "audio_session");
    let mut sound = connect(&server, "audio_stream_v1", true);
    put(
        &mut sound,
        json!({"session":header["audioSession"],"rate":48000,"channels":2,"bits":16,"clockBase":123}),
    );
    assert_eq!(get(&mut sound)["reason"], "audio_ready");
    drop(sound);
    drop(phone);
    let until = Instant::now() + Duration::from_secs(3);
    while server.connected() && Instant::now() < until {
        thread::sleep(Duration::from_millis(10))
    }
    assert!(!server.connected());
    assert_eq!(server.mirror_label(), "邀请投屏");
    drop(video);
    drop(server);
    drop(w);
    for p in ["workspace.lock", "companion.bin"] {
        fs::remove_file(root.join(p)).unwrap()
    }
    fs::remove_dir(root.join("todo")).unwrap();
    remove_checkpoint(&root, None);
    fs::remove_dir(root).unwrap();
}
#[test]
fn paired_update_offers_and_downloads_only_the_verified_fixture() {
    let root = std::env::temp_dir().join(format!("mori-update-{}", draft::id().unwrap()));
    let w = Worker::start(0, root.clone()).unwrap();
    assert!(matches!(next(&w), Reply::Loaded(_)));
    assert!(w.send(Command::Start(Ipv4Addr::LOCALHOST)));
    let Reply::Started(server) = next(&w) else {
        panic!("listener")
    };
    server.confirm_fixture();
    let check = || get(&mut connect(&server, "update_check", true));
    assert_eq!(check()["release"], Value::Null);
    let dir = root.join("update-fixture");
    fs::create_dir(&dir).unwrap();
    let apk = dir.join("Mori.apk");
    let bytes = vec![31u8; 153221];
    let hash = digest(&bytes).unwrap();
    let info = json!({"PackageName":"dev.mori","versionCode":18,"versionName":"1.2.3-test",
        "sha256":hash,"sizeBytes":bytes.len(),"ignored":"must not travel"});
    fs::write(dir.join("release.json"), info.to_string()).unwrap();
    fs::write(&apk, &bytes).unwrap();
    let watch = get(&mut connect(&server, "update_watch", true));
    assert!(watch.get("release").is_none());
    assert_eq!(watch["files"], json!([]));
    let reply = check();
    assert_eq!(reply["release"]["sha256"], hash.to_ascii_uppercase());
    assert_eq!(reply["release"]["versionCode"], 18);
    assert!(reply["release"].get("ignored").is_none());
    assert_eq!(reply["files"], json!([]));
    assert_eq!(check()["release"], reply["release"]);
    assert!(reply["release"].get("signerSha256").is_none());
    let mut signed = info.clone();
    signed["signerSha256"] = json!("bad");
    super::super::store::atomic(&dir.join("release.json"), signed.to_string().as_bytes()).unwrap();
    assert_eq!(check()["release"], Value::Null);
    signed["signerSha256"] = json!("ab".repeat(32));
    super::super::store::atomic(&dir.join("release.json"), signed.to_string().as_bytes()).unwrap();
    assert_eq!(check()["release"]["signerSha256"], "AB".repeat(32));
    let start = |expected: &str, valid| {
        request(
            &server,
            json!({"kind":"update_download","updateHash":expected}),
            valid,
        )
    };
    assert_eq!(get(&mut start(&hash, false))["reason"], "unauthorized");
    assert_eq!(
        get(&mut start(&"0".repeat(64), true))["reason"],
        "update_changed"
    );
    let mut stream = start(&hash, true);
    assert_eq!(get(&mut stream)["sizeBytes"], bytes.len());
    let mut received = vec![0; bytes.len()];
    stream.read_exact(&mut received).unwrap();
    assert_eq!(received, bytes);
    drop(stream);
    // A client can finish reading before the sender drops its read-only
    // handle. Swap the file as the updater does, without writing through it.
    super::super::store::atomic(&apk, &vec![7; bytes.len()]).unwrap();
    assert_eq!(get(&mut start(&hash, true))["reason"], "update_changed");
    super::super::store::atomic(&dir.join("release.json"), b"bad metadata").unwrap();
    assert_eq!(check()["release"], Value::Null);
    drop(server);
    drop(w);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn restart_unlock_and_pause_keep_the_original_phone_identity() {
    let root = std::env::temp_dir().join(format!("mori-connect-{}", draft::id().unwrap()));
    let open = || App::new(Worker::start(0, root.clone()).unwrap()).unwrap();
    fn wait(app: &mut App, ready: impl Fn(&App) -> bool) {
        let end = Instant::now() + Duration::from_secs(6);
        while !ready(app) {
            assert!(Instant::now() < end, "timed out: {:?}", app.error);
            app.receive();
            app.restore_link();
            assert_eq!(app.error, None);
            thread::sleep(Duration::from_millis(3));
        }
    }
    let paste = json!({"kind":"hello","clipboard":true,"clipboardVersion":2,"pasteControl":1});
    let (addr, pin, token);
    {
        let mut a = open();
        wait(&mut a, |a| a.loaded);
        assert!(a.peer.is_none() && !a.link_allowed);
        a.change_device(devices::Edit::Add("测试手机".into()));
        wait(&mut a, |a| !a.busy);
        a.link_allowed = true;
        a.request(Command::Start(Ipv4Addr::LOCALHOST));
        wait(&mut a, |a| a.peer.is_some());
        let s = a.peer.as_ref().unwrap();
        s.confirm_fixture();
        addr = s.addr;
        pin = s.pin.clone();
        token = s.token.clone();
        let mut peer = connect(s, "companion_watch", true);
        put(&mut peer, paste.clone());
        let hello = get(&mut peer);
        assert_eq!(hello["reason"], "companion_ready");
        assert_eq!(hello["pasteActive"], true);
    }
    {
        let mut a = open();
        wait(&mut a, |a| a.peer.is_some());
        let s = a.peer.as_ref().unwrap();
        assert_eq!((&s.addr, &s.pin, &s.token), (&addr, &pin, &token));
        assert!(s.discover(true).is_none());
        assert_eq!(get(&mut connect(s, "ping", false))["ok"], false);
        let mut watch = connect(s, "device_watch", true);
        let hello = get(&mut watch);
        assert_eq!(hello["selected"], true);
        assert_eq!(hello["selectRequest"], "");
        let mut sync = connect(s, "companion_watch", true);
        put(&mut sync, paste.clone());
        let hello = get(&mut sync);
        assert_eq!(hello["reason"], "companion_ready");
        assert_eq!(hello["pasteActive"], true);
        a.activate(Action::Live);
        assert!(!a.peer.as_ref().unwrap().instant());
        a.close_connections();
        assert!(a.peer.is_none());
        a.resume_session();
        a.close_connections();
        a.resume_session();
        wait(&mut a, |a| a.peer.is_some());
        assert_eq!(
            get(&mut connect(a.peer.as_ref().unwrap(), "ping", true))["reason"],
            "pong"
        );
        a.activate(Action::Disconnect);
        assert!(a.peer.is_none() && !a.link_allowed);
    }
    {
        let mut a = open();
        wait(&mut a, |a| a.loaded);
        assert!(a.paired && !a.link_allowed && a.peer.is_none());
        a.close_connections();
        a.resume_session();
        assert!(a.peer.is_none() && !a.link_allowed);
        a.activate(Action::Connect);
        wait(&mut a, |a| a.peer.is_some());
        assert_eq!(a.peer.as_ref().unwrap().addr, addr);
        let mut sync = connect(a.peer.as_ref().unwrap(), "companion_watch", true);
        put(&mut sync, paste);
        assert_eq!(get(&mut sync)["pasteActive"], false);
        drop(sync);
        a.activate(Action::Revoke);
        a.activate(Action::Choice(0));
        wait(&mut a, |a| !a.busy);
        assert!(!a.paired && !a.link_allowed);
    }
    let mut last = open();
    wait(&mut last, |a| a.loaded);
    assert!(last.peer.is_none() && !last.paired && !last.link_allowed);
    drop(last);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn two_phone_selection_is_scoped_to_the_current_workspace() {
    phone_switch(false)
}
#[test]
fn migrated_shared_endpoint_keeps_each_phone_isolated() {
    phone_switch(true)
}
fn phone_switch(shared: bool) {
    fn ready(app: &mut App) {
        let deadline = Instant::now() + Duration::from_secs(6);
        while app.busy {
            assert!(Instant::now() < deadline, "profile did not commit");
            app.receive();
            thread::sleep(Duration::from_millis(3));
        }
        assert_eq!(app.error, None);
    }
    fn start(app: &mut App) -> Peer {
        app.link_allowed = true;
        app.request(Command::Start(Ipv4Addr::LOCALHOST));
        ready(app);
        app.peer.as_ref().unwrap().confirm_fixture();
        let mut watch = connect(app.peer.as_ref().unwrap(), "device_watch", true);
        let msg = get(&mut watch);
        assert_eq!(msg["selected"], true);
        assert_eq!(msg["selectRequest"], "");
        watch
    }
    let root = std::env::temp_dir().join(format!("mori-switch-{}", draft::id().unwrap()));
    let mut app = App::new(Worker::start(0, root.clone()).unwrap()).unwrap();
    ready(&mut app);
    app.change_device(devices::Edit::Add("手机 A".into()));
    ready(&mut app);
    let a = app.book.current.clone();
    let mut watch_a = start(&mut app);
    let first_gate = app.peer.as_ref().unwrap().gate.clone();
    let mut data = connect(app.peer.as_ref().unwrap(), "companion_watch", true);
    put(&mut data, json!({"kind":"hello"}));
    assert_eq!(get(&mut data)["reason"], "companion_ready");
    app.input = "未保存草稿".into();
    app.change_device(devices::Edit::Add("手机 B".into()));
    ready(&mut app);
    let b = app.book.current.clone();
    if shared {
        let mut identity = Identity::load(&root.join("phones").join(&a)).unwrap();
        identity.token = "8".repeat(64);
        identity.save(&root.join("phones").join(&b)).unwrap();
    }
    assert!(!first_gate.live());
    assert!(!matches!(data.read_line(&mut String::new()),Ok(n) if n>0));
    assert_eq!(app.input, "未保存草稿");
    assert_eq!(get(&mut watch_a)["selected"], false);
    let mut watch_b = start(&mut app);
    let idle = &app.reconnect[&a];
    if shared {
        assert_eq!(idle.addr, app.peer.as_ref().unwrap().addr);
    }
    assert_eq!(
        get(&mut connect(idle, "companion_watch", true))["reason"],
        "device_inactive"
    );
    assert_eq!(
        get(&mut connect(idle, "device_select", false))["reason"],
        "unauthorized"
    );
    let mut selecting = connect(idle, "device_select", true);
    let until = Instant::now() + Duration::from_secs(3);
    while !app.requested_switch() {
        assert!(Instant::now() < until);
        thread::sleep(Duration::from_millis(5));
    }
    assert!(app.switching);
    ready(&mut app);
    assert_eq!(get(&mut selecting)["reason"], "device_selected");
    assert_eq!(app.book.current, a);
    assert_eq!(devices::Book::read(&root).unwrap().current, a);
    assert_eq!(app.input, "未保存草稿");
    assert!(!first_gate.live());
    let chosen = get(&mut watch_a);
    assert_eq!(chosen["selected"], true);
    assert_eq!(chosen["selectRequest"], "");
    assert_eq!(get(&mut watch_b)["selected"], false);
    app.change_device(devices::Edit::Switch(b.clone()));
    ready(&mut app);
    let selected = get(&mut watch_b);
    assert_eq!(selected["selected"], true);
    let ticket = selected["selectRequest"].as_str().unwrap();
    assert_eq!(ticket.len(), 32);
    let server = app.peer.as_ref().unwrap();
    assert!(server.waiting());
    let mut later = connect(server, "device_watch", true);
    assert_eq!(get(&mut later)["selectRequest"], "");
    let ack = |endpoint: &Standby, id: &str| {
        get(&mut request(
            endpoint,
            json!({"kind":"device_ack","selectionTicket":id}),
            true,
        ))
    };
    assert_eq!(ack(&app.reconnect[&a], ticket)["ok"], false);
    assert_eq!(ack(server, "wrong")["ok"], false);
    assert_eq!(ack(server, ticket)["ok"], true);
    assert_eq!(get(&mut watch_b)["selectRequest"], "");
    assert_eq!(ack(server, ticket)["ok"], false);
    assert!(!server.waiting());
    app.activate(Action::Switch(1));
    let retry = get(&mut watch_b);
    assert_eq!(retry["retryRequest"].as_str().unwrap().len(), 32);
    assert_ne!(retry["selectRequest"], ticket);
    let server = app.peer.as_ref().unwrap();
    let declined = get(&mut request(
        server,
        json!({"kind":"device_ack",
        "selectionTicket":retry["selectRequest"],"deferred":true}),
        true,
    ));
    assert_eq!(declined["ok"], true);
    assert!(server.selection_deferred() && !server.waiting());
    assert_eq!(app.link_status(), "请先完成手机操作");
    app.activate(Action::Connect);
    assert!(app.peer.as_ref().unwrap().waiting());
    assert!(!app.peer.as_ref().unwrap().selection_deferred());
    let stopped = app.peer.as_ref().unwrap().gate.clone();
    app.activate(Action::Disconnect);
    assert!(!stopped.live() && app.paired && app.peer.is_none());
    app.activate(Action::Revoke);
    app.activate(Action::Choice(0));
    ready(&mut app);
    assert!(!app.paired);
    assert!(!root.join("phones").join(&b).join("companion.bin").exists());
    let control = app.reconnect[&a].control.clone();
    app.close_connections();
    assert!(control.stopped.load(Ordering::Acquire));
    assert!(app.reconnect.is_empty() && app.peer.is_none());
    drop(app);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn live_paste_permissions_change_without_replacing_the_companion_session() {
    let root = std::env::temp_dir().join(format!("mori-paste-{}", draft::id().unwrap()));
    let worker = Worker::start(0, root.clone()).unwrap();
    assert!(matches!(next(&worker), Reply::Loaded(_)));
    assert!(worker.send(Command::Start(Ipv4Addr::LOCALHOST)));
    let Reply::Started(server) = next(&worker) else {
        panic!("listener")
    };
    server.confirm_fixture();
    let mut peer = connect(&server, "companion_watch", true);
    put(
        &mut peer,
        json!({"kind":"hello","clipboard":false,"clipboardVersion":2,"pasteControl":1}),
    );
    let hello = get(&mut peer);
    assert_eq!(hello["pasteControl"], 1);
    assert_eq!(hello["pasteActive"], false);
    let connection = server.connection().unwrap();
    let policy = |revision: u64, enabled| json!({"kind":"paste_permission","revision":revision,"enabled":enabled});
    let state = |p: &mut Peer| {
        for _ in 0..6 {
            let msg = get(p);
            if msg["kind"] == "paste_state" {
                return msg;
            }
            assert_eq!(msg["kind"], "pong");
        }
        panic!("clipboard permission reply")
    };
    put(&mut peer, policy(1, true));
    assert_eq!(state(&mut peer)["active"], true);
    server.toggle().unwrap();
    assert_eq!(state(&mut peer)["active"], false);
    assert!(server.permits_live() && !server.instant());
    let pause = root.join("paste.paused");
    let reopened = live::PasteAccess::load(&pause);
    reopened.phone(true);
    assert!(!reopened.active());
    assert!(live::PasteAccess::load(&root.join("other/paste.paused")).desktop());
    server.toggle().unwrap();
    let reopened = live::PasteAccess::load(&pause);
    assert!(!reopened.active());
    reopened.phone(true);
    assert!(reopened.active());
    let on = state(&mut peer);
    assert_eq!(on["active"], true);
    let epoch = on["pasteEpoch"].as_u64().unwrap();
    put(&mut peer, policy(2, false));
    assert_eq!(state(&mut peer)["active"], false);
    server.toggle().unwrap();
    assert!(!server.permits_live() && !server.instant());
    put(&mut peer, policy(1, true));
    put(&mut peer, json!({"kind":"ping"}));
    assert_eq!(get(&mut peer)["kind"], "pong");
    assert!(!server.permits_live());
    put(&mut peer, policy(3, true));
    let restored = state(&mut peer);
    assert_eq!(restored["active"], true);
    let current = restored["pasteEpoch"].as_u64().unwrap();
    assert_ne!(epoch, current);
    let copy = |id, token| json!({"kind":"clipboard","pasteEpoch":token,"id":id,"text":"sample","seq":1,"at":planner::now()});
    put(&mut peer, copy("old", epoch));
    assert_eq!(get(&mut peer)["status"], "disabled");
    put(&mut peer, copy("new", current));
    assert_eq!(get(&mut peer)["status"], "applied");
    assert_eq!(server.connection(), Some(connection));
    drop(peer);
    drop(server);
    drop(worker);
    fs::remove_dir_all(root).unwrap()
}
#[test]
fn android_frames_over_loopback_tls() {
    let root = std::env::temp_dir().join(format!("mori-loop-{}", draft::id().unwrap()));
    let w = Worker::start(0, root.clone()).unwrap();
    assert!(matches!(next(&w), Reply::Loaded(_)));
    let sample = Draft {
        title: "电脑事项".into(),
        day: "2026-12-12".into(),
        minute: -1,
        ..Default::default()
    };
    assert!(w.send(Command::Add(sample, None)));
    assert!(matches!(next(&w), Reply::Saved(_)));
    assert!(w.send(Command::Start(Ipv4Addr::LOCALHOST)));
    let Reply::Started(server) = next(&w) else {
        panic!("listener")
    };
    server.confirm_fixture();
    let mut rejected = connect(&server, "ping", false);
    assert_eq!(get(&mut rejected)["ok"], false);
    drop(rejected);
    let mut peer = connect(&server, "companion_watch", true);
    put(
        &mut peer,
        json!({"kind":"hello","todoVersion":2,"historyVersion":2,"clipboard":true,"clipboardVersion":2}),
    );
    assert_eq!(get(&mut peer)["reason"], "companion_ready");
    receive(
        &mut peer,
        json!({"kind":"history_begin","count":0,"vector":[0,0],"epoch":[0,0],
            "policy":[0,0],"sensitivePolicy":[0,0],"recording":true,"sensitive":false,"id":"first-history"}),
        vec![],
    );
    let history = get(&mut peer);
    assert_eq!(history["kind"], "history_begin");
    assert!(!server.snapshots_confirmed());
    receive(
        &mut peer,
        json!({"kind":"todo_begin","base":-1,"count":0,"clock":0,"version":1,"id":"initial"}),
        vec![],
    );
    let todo = get(&mut peer);
    assert_eq!(todo["accepted"], "initial");
    let original_clock = todo["clock"].clone();
    for kind in ["history_error", "todo_done", "history_row", "todo_end"] {
        put(&mut peer, json!({"kind":kind,"id":"retired","index":0}));
    }
    let rows = drain(&mut peer, todo);
    assert_eq!(rows.len(), 1);
    assert!(drain(&mut peer, history).is_empty());
    assert!(!server.sync_paused(false) && !server.sync_paused(true));
    assert!(server.instant());
    put(&mut peer, json!({"kind":"ping"}));
    assert_eq!(get(&mut peer)["kind"], "pong");
    assert!(server.snapshots_confirmed());
    let session = server.connection().unwrap();
    assert!(server.gate.accepts_attachment(session));
    assert!(!server.gate.accepts_attachment(session.wrapping_add(1)));
    server.toggle().unwrap();
    let live = json!({"kind":"clipboard","text":"copy","seq":1,"id":"clip","at":planner::now()});
    put(&mut peer, live.clone());
    assert_eq!(get(&mut peer)["status"], "disabled");
    server.toggle().unwrap();
    put(&mut peer, live.clone());
    assert_eq!(get(&mut peer)["status"], "applied");
    put(&mut peer, live);
    assert_eq!(get(&mut peer)["status"], "applied");
    server.toggle().unwrap();
    let mut task = rows[0].clone();
    task["fields"]["done"] = json!({"actor":0,"clock":5,"value":true});
    task["fields"]["content"] = json!({"actor":0,"clock":1,"value":"old"});
    let key = "0123456789abcdef0123456789abcdef";
    let sha = digest(b"note").unwrap();
    let reg = |value: Value| json!({"clock":4,"actor":0,"value":value});
    let file = json!({"id":key,"kind":"attachment","deleted":false,"fields":{
        "parent":reg(task["id"].clone()),"sha":reg(json!(sha)),"size":reg(json!(4)),"name":reg(json!("note.txt"))}});
    receive(
        &mut peer,
        json!({"kind":"todo_begin","base":original_clock,"count":2,"clock":5,"version":1,"id":"android"}),
        vec![task.clone(), file],
    );
    let Reply::PeerTasks(items, plan) = next(&w) else {
        panic!("task commit")
    };
    assert_eq!(items[0].text, "电脑事项");
    assert!(items[0].done);
    assert_eq!(plan.files.len(), 1);
    let begin = get(&mut peer);
    let applied_clock = begin["clock"].as_u64().unwrap();
    assert_eq!(drain(&mut peer, begin).len(), 2);
    let mut bad_file = connect(&server, "todo_blob", true);
    put(&mut bad_file, json!({"id":key,"sha":sha}));
    assert_eq!(get(&mut bad_file)["have"], false);
    put(&mut bad_file, json!({"mode":"upload"}));
    get(&mut bad_file);
    put(&mut bad_file, json!({"offset":0}));
    get(&mut bad_file);
    bad_file.get_mut().write_all(b"oops").unwrap();
    bad_file.get_mut().flush().unwrap();
    let mut line = String::new();
    assert!(!matches!(bad_file.read_line(&mut line),Ok(n) if n>0));
    drop(bad_file);
    // Quit after a partial payload. The next connection must negotiate
    // the exact retained prefix without publishing an incomplete attachment.
    let mut interrupted = connect(&server, "todo_blob", true);
    put(&mut interrupted, json!({"id":key,"sha":sha}));
    assert_eq!(get(&mut interrupted)["have"], false);
    put(&mut interrupted, json!({"mode":"upload"}));
    assert_eq!(get(&mut interrupted)["offset"], 0);
    put(&mut interrupted, json!({"offset":0}));
    assert_eq!(get(&mut interrupted)["ok"], true);
    interrupted.get_mut().write_all(b"no").unwrap();
    interrupted.get_mut().flush().unwrap();
    interrupted
        .get_mut()
        .sock
        .shutdown(Shutdown::Write)
        .unwrap();
    assert!(!matches!(interrupted.read_line(&mut line),Ok(n) if n>0));
    drop(interrupted);
    assert!(!server.attachment_saved(key, &sha));
    let mut file = connect(&server, "todo_blob", true);
    put(&mut file, json!({"id":key,"sha":sha}));
    assert_eq!(get(&mut file)["have"], false);
    put(&mut file, json!({"mode":"upload"}));
    let prefix = digest(b"no").unwrap();
    let offer = get(&mut file);
    assert_eq!(offer["offset"], 2);
    assert_eq!(offer["prefix"], prefix);
    put(&mut file, json!({"offset":2}));
    assert_eq!(get(&mut file)["offset"], 2);
    file.get_mut().write_all(b"te").unwrap();
    file.get_mut().flush().unwrap();
    assert_eq!(get(&mut file)["ok"], true);
    assert!(matches!(next(&w), Reply::PeerBlob(_)));
    assert!(server.attachment_saved(key, &sha));
    assert!(!server.attachment_saved(key, &"00".repeat(32)));
    drop(file);
    let mut download = connect(&server, "todo_blob", true);
    put(&mut download, json!({"id":key,"sha":sha}));
    assert_eq!(get(&mut download)["have"], true);
    put(
        &mut download,
        json!({"mode":"download","offset":2,"prefix":digest(b"xx").unwrap()}),
    );
    assert_eq!(get(&mut download)["offset"], 0);
    let mut bytes = [0u8; 4];
    download.read_exact(&mut bytes).unwrap();
    assert_eq!(bytes, *b"note");
    assert!(!server.attachment_saved(key, &sha));
    put(&mut download, json!({"saved":true}));
    assert_eq!(get(&mut download)["ok"], true);
    assert!(server.attachment_saved(key, &sha));
    drop(download);
    let mut resumed = connect(&server, "todo_blob", true);
    put(&mut resumed, json!({"id":key,"sha":sha}));
    assert_eq!(get(&mut resumed)["have"], true);
    put(
        &mut resumed,
        json!({"mode":"download","offset":2,"prefix":prefix}),
    );
    assert_eq!(get(&mut resumed)["offset"], 2);
    let mut suffix = [0u8; 2];
    resumed.read_exact(&mut suffix).unwrap();
    assert_eq!(&suffix, b"te");
    put(&mut resumed, json!({"saved":true}));
    assert_eq!(get(&mut resumed)["ok"], true);
    drop(resumed);
    let text = "来自手机";
    let row = json!({"text":text,"id":digest(text.as_bytes()).unwrap(),"dots":[1,0],"at":planner::now(),"source":0,"secret":false});
    receive(
        &mut peer,
        json!({"kind":"history_begin","count":1,"vector":[1,0],"epoch":[0,0],"policy":[0,0],"sensitivePolicy":[0,0],"recording":true,"sensitive":false,"id":"mobile"}),
        vec![row],
    );
    let Reply::PeerHistory(view) = next(&w) else {
        panic!("history commit")
    };
    assert_eq!(view.rows[0].body.as_ref(), text);
    let begin = get(&mut peer);
    assert_eq!(drain(&mut peer, begin)[0]["text"], text);
    let deleted = json!({"id":task["id"],"deleted":true,"removedAt":applied_clock+1,"fields":{},"kind":"item"});
    receive(
        &mut peer,
        json!({"kind":"todo_begin","base":applied_clock,"count":1,"clock":applied_clock+1,"version":1,"id":"remove"}),
        vec![deleted],
    );
    assert!(matches!(next(&w),Reply::PeerTasks(v,_) if v.is_empty()));
    let begin = get(&mut peer);
    drain(&mut peer, begin);
    put(
        &mut peer,
        json!({"kind":"todo_begin","count":1,"clock":2,"version":1,"id":"partial"}),
    );
    assert_eq!(get(&mut peer)["index"], 0);
    put(&mut peer, json!({"kind":"ping"}));
    assert_eq!(get(&mut peer)["kind"], "pong");
    assert!(!server.snapshots_confirmed());
    put(
        &mut peer,
        json!({"kind":"todo_row","row":task,"index":9,"id":"partial"}),
    );
    assert_eq!(get(&mut peer)["kind"], "todo_error");
    assert!(server.sync_paused(false));
    assert!(!server.gate.accepts_attachment(session));
    assert!(!server.sync_paused(true));
    assert!(server.connected() && !server.failed());
    drop(server);
    drop(peer);
    drop(w);
    assert!(store::Profile::open(root.clone())
        .unwrap()
        .1
        .items
        .is_empty());
    for file in [
        "companion.bin",
        "paste.paused",
        "todo/state.bin",
        "clipboard-history.bin",
        "workspace.lock",
    ] {
        fs::remove_file(root.join(file)).unwrap()
    }
    fs::remove_dir(root.join("todo/files")).unwrap();
    fs::remove_dir(root.join("todo")).unwrap();
    remove_checkpoint(&root, None);
    fs::remove_dir(root).unwrap();
}
