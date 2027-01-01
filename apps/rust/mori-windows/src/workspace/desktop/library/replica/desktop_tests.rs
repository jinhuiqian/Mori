use super::*;

fn phone(text: &str) -> History {
    let mut h = History::default();
    assert!(h.capture(text.into(), now()).unwrap());
    h.vector = [1, 0];
    h.rows[0].dots = [1, 0];
    h.rows[0].source = 0;
    h
}
fn send(h: &mut Library, dir: &Path, peer: &str, data: &History) {
    h.merge_history(dir, peer, serde_json::to_value(data).unwrap(), &|| true)
        .unwrap();
}
fn receive(h: &mut Library, dir: &Path, peer: &str, client: &History) -> History {
    let packet = h.snapshot(dir, peer).unwrap();
    assert!(packet.get("phoneClocks").is_none());
    let remote = History::checked(serde_json::from_value(packet).unwrap()).unwrap();
    client.merge(&remote).unwrap()
}

#[test]
fn two_phones_with_the_same_counter_and_delayed_clears() {
    let dir = std::env::temp_dir().join(format!("mori-hub-{}", draft::id().unwrap()));
    fs::create_dir(&dir).unwrap();
    let mut hub = Library::default();
    let a = phone("来自手机 A");
    let b = phone("来自手机 B");
    send(&mut hub, &dir, "a:1", &a);
    let mut client_a = receive(&mut hub, &dir, "a:1", &a);
    assert_eq!(client_a.rows.len(), 1);
    let early_b = receive(&mut hub, &dir, "b:1", &b);
    assert_eq!(early_b.rows.len(), 2);
    send(&mut hub, &dir, "b:1", &b);
    let mut hub = Library::default();
    let both = receive(&mut hub, &dir, "b:1", &b);
    assert_eq!(both.rows.len(), 2);
    assert!(both
        .rows
        .iter()
        .any(|r| r.dots == [1, 0] && &*r.text == "来自手机 B"));
    assert!(both
        .rows
        .iter()
        .any(|r| r.dots[1] != 0 && r.dots[0] == 0 && &*r.text == "来自手机 A"));
    send(&mut hub, &dir, "a:1", &a);
    assert_eq!(hub.history.as_ref().unwrap().rows.len(), 2);
    // A was offline before it saw B's addition. Only A's observed item
    // should disappear when A sends a clear.
    client_a.rows.clear();
    client_a.epoch = [client_a.clock().unwrap(), 0];
    send(&mut hub, &dir, "a:1", &client_a);
    let after = receive(&mut hub, &dir, "b:1", &both);
    assert_eq!(after.rows.len(), 1);
    assert_eq!(after.rows[0].text.as_ref(), "来自手机 B");
    // A replacement installation can have an unrelated, larger empty
    // vector. It must not clear the desktop or inherit the old phone clock.
    let mut replacement = History::default();
    replacement.vector = [0, 999];
    replacement.epoch = [1000, 0];
    send(&mut hub, &dir, "a:2", &replacement);
    let new_a = receive(&mut hub, &dir, "a:2", &replacement);
    assert_eq!(new_a.rows.len(), 1);
    assert_eq!(new_a.vector[0], 0);
    let prior = fs::read(dir.join(HISTORY)).unwrap();
    let stopped = hub.merge_history(
        &dir,
        "a:2",
        serde_json::to_value(phone("late")).unwrap(),
        &|| false,
    );
    assert!(stopped.is_err());
    assert_eq!(fs::read(dir.join(HISTORY)).unwrap(), prior);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn old_phone_only_records_become_desktop_records_once() {
    let dir = std::env::temp_dir().join(format!("mori-old-{}", draft::id().unwrap()));
    fs::create_dir(&dir).unwrap();
    let old = phone("旧记录");
    write(&dir, HISTORY, &old).unwrap();
    let mut hub = Library::default();
    let out = receive(&mut hub, &dir, "new:1", &History::default());
    assert_eq!(out.rows.len(), 1);
    let saved = History::open(&dir).unwrap();
    assert_eq!(saved.rows[0].dots[0], 0);
    assert!(saved.rows[0].dots[1] > 0);
    let mut hub = Library::default();
    assert_eq!(hub.snapshot(&dir, "new:2").unwrap()["vector"][0], 0);
    assert_eq!(History::open(&dir).unwrap().vector, saved.vector);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn clear_from_a_cannot_delete_offline_copies_on_b_in_either_delivery_order() {
    for desktop_first in [false, true] {
        let dir = std::env::temp_dir().join(format!("mori-offline-{}", draft::id().unwrap()));
        fs::create_dir(&dir).unwrap();
        let mut hub = Library::default();
        let mut a = phone("已同步");
        send(&mut hub, &dir, "a:1", &a);
        a = receive(&mut hub, &dir, "a:1", &a);
        let mut b = receive(&mut hub, &dir, "b:1", &History::default());
        send(&mut hub, &dir, "b:1", &b);
        a.rows.clear();
        a.epoch = [a.clock().unwrap(), 0];
        send(&mut hub, &dir, "a:1", &a);
        assert!(hub.history.as_ref().unwrap().rows.is_empty());
        let mut addition = phone("离线新增").rows.remove(0);
        b.vector[0] = b.clock().unwrap();
        addition.dots[0] = b.vector[0];
        b.rows.push(addition);
        if desktop_first {
            b = receive(&mut hub, &dir, "b:1", &b);
        }
        send(&mut hub, &dir, "b:1", &b);
        let mut hub = Library::default();
        for (peer, client) in [("b:1", b), ("a:1", a)] {
            let accepted = receive(&mut hub, &dir, peer, &client);
            assert_eq!(accepted.rows.len(), 1);
            assert_eq!(accepted.rows[0].text.as_ref(), "离线新增");
        }
        fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn phone_delete_during_echo_does_not_resurrect_on_the_next_connection() {
    let dir = std::env::temp_dir().join(format!("mori-echo-{}", draft::id().unwrap()));
    fs::create_dir(&dir).unwrap();
    let mut hub = Library::default();
    let mut a = phone("删除测试");
    send(&mut hub, &dir, "a:1", &a);
    let mut hub = Library::default();
    a.rows.clear();
    assert!(receive(&mut hub, &dir, "a:1", &a).rows.is_empty());
    send(&mut hub, &dir, "a:1", &a);
    assert!(History::open(&dir).unwrap().rows.is_empty());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sensitive_history_never_crosses_the_wire_or_changes_recording_on_the_receiver() {
    let dir = std::env::temp_dir().join(format!("mori-private-{}", draft::id().unwrap()));
    fs::create_dir(&dir).unwrap();
    let mut hub = Library::default();
    let mut a = History::default();
    a.sensitive_policy = [30, 0];
    a.sensitive = true;
    a.policy = [31, 0];
    a.recording = false;
    send(&mut hub, &dir, "a:1", &a);
    // The initial upload of an unknown phone cannot authorize deletion by
    // omission. Establish B's own timeline before its explicit later clear.
    send(&mut hub, &dir, "b:1", &History::default());
    let local = hub.history.as_mut().unwrap();
    assert!(local.recording && !local.sensitive);
    assert!(!local.capture_marked("private".into(), now(), true).unwrap());
    local.sensitive = true;
    local.sensitive_policy = [2, 1];
    assert!(local.capture_marked("private".into(), now(), true).unwrap());
    assert!(local.capture("ordinary".into(), now()).unwrap());
    let private_id = digest(b"private").unwrap();
    let packet = hub.snapshot(&dir, "b:1").unwrap();
    assert_eq!(packet["rows"].as_array().unwrap().len(), 1);
    assert_eq!(packet["rows"][0]["text"], "ordinary");
    assert!(!packet.to_string().contains("private") && !packet.to_string().contains(&private_id));
    assert_eq!(packet["sensitive"], false);
    let mut b = History::checked(serde_json::from_value(packet).unwrap()).unwrap();
    b.rows.clear();
    b.epoch = [b.clock().unwrap(), 0];
    send(&mut hub, &dir, "b:1", &b);
    let final_state = History::open(&dir).unwrap();
    assert_eq!(final_state.rows.len(), 1);
    assert!(final_state.sensitive && final_state.rows[0].secret);
    let mut forbidden = phone("rejected sensitive");
    forbidden.rows[0].secret = true;
    assert!(hub
        .merge_history(
            &dir,
            "a:1",
            serde_json::to_value(forbidden).unwrap(),
            &|| true
        )
        .is_err());
    fs::remove_dir_all(dir).unwrap();
}
