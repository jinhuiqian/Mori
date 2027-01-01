use super::*;

fn wait(app: &mut App, done: impl Fn(&App) -> bool) {
    let until = Instant::now() + Duration::from_secs(6);
    while !done(app) {
        assert!(
            Instant::now() < until,
            "unexpected connection state: {:?}",
            app.error
        );
        app.receive();
        assert_eq!(app.error, None);
        thread::sleep(Duration::from_millis(3));
    }
}
fn open(root: &std::path::Path) -> App {
    let mut app = App::new(Worker::start(0, root.to_owned()).unwrap()).unwrap();
    wait(&mut app, |a| a.loaded);
    app
}
fn begin(app: &mut App) {
    app.link_allowed = true;
    app.request(Command::Start(Ipv4Addr::LOCALHOST));
    wait(app, |a| a.peer.is_some() && !a.busy);
    app.peer.as_ref().unwrap().discover(true);
}
fn add(app: &mut App) {
    app.change_device(devices::Edit::Invite("第二台".into()));
    wait(app, |a| !a.busy);
    begin(app);
}
fn fixture(test: impl FnOnce(&std::path::Path)) {
    let dir = std::env::temp_dir().join(format!("mori-links-{}", draft::id().unwrap()));
    test(&dir);
    fs::remove_dir_all(&dir).unwrap();
}
#[test]
fn cancel_or_crash_during_pairing_returns_to_previous_phone() {
    fixture(|dir| {
        let mut app = open(dir);
        begin(&mut app);
        assert!(!dir.join("companion.bin").exists());
        app.peer.as_ref().unwrap().confirm_fixture();
        let address = app.peer.as_ref().unwrap().addr;
        add(&mut app);
        assert!(!app
            .book
            .connection_root(dir)
            .unwrap()
            .join("companion.bin")
            .exists());
        app.cancel_new_pairing();
        wait(&mut app, |a| !a.busy);
        assert!(app.book.current.is_empty() && app.paired);
        assert_eq!(app.book.count(), 0);
        assert_eq!(app.peer.as_ref().unwrap().addr, address);
        add(&mut app);
        drop(app);
        let mut again = open(dir);
        wait(&mut again, |a| a.peer.is_some());
        assert!(again.book.current.is_empty() && !again.book.idle);
        assert_eq!(again.book.count(), 0);
        assert_eq!(again.peer.as_ref().unwrap().addr, address);
    })
}
#[test]
fn locking_while_waiting_rolls_back_the_invitation_but_keeps_confirmed_phones() {
    fixture(|dir| {
        let mut app = open(dir);
        begin(&mut app);
        app.peer.as_ref().unwrap().confirm_fixture();
        let first = app.peer.as_ref().unwrap().addr;
        add(&mut app);
        app.close_connections();
        wait(&mut app, |a| !a.busy);
        assert!(app.book.current.is_empty() && app.paired && app.peer.is_none());
        assert_eq!(app.book.count(), 0);
        app.resume_session();
        wait(&mut app, |a| a.peer.is_some());
        assert_eq!(app.peer.as_ref().unwrap().addr, first);
        add(&mut app);
        app.peer.as_ref().unwrap().confirm_fixture();
        let second = app.book.current.clone();
        app.close_connections();
        app.resume_session();
        wait(&mut app, |a| a.peer.is_some());
        assert_eq!(app.book.current, second);
    })
}

#[test]
fn active_removal_never_auto_selects_a_different_phone() {
    fixture(|dir| {
        let mut app = open(dir);
        begin(&mut app);
        app.peer.as_ref().unwrap().confirm_fixture();
        add(&mut app);
        app.peer.as_ref().unwrap().confirm_fixture();
        app.change_device(devices::Edit::Archive);
        wait(&mut app, |a| !a.busy);
        assert!(app.book.idle && !app.paired && app.peer.is_none());
        assert!(dir.join("companion.bin").is_file());
        drop(app);
        let mut again = open(dir);
        wait(&mut again, |a| a.reconnect.contains_key(""));
        assert!(again.book.idle && !again.paired && again.peer.is_none());
        assert_eq!(
            get(&mut connect(&again.reconnect[""], "companion_watch", true))["reason"],
            "device_inactive"
        );
        again.activate(Action::Switch(usize::MAX));
        wait(&mut again, |a| a.peer.is_some());
        assert!(!again.book.idle && again.paired);
    })
}
#[test]
fn removing_an_inactive_phone_never_selects_it_or_interrupts_active_transfers() {
    fn choose(app: &mut App, label: &str) {
        let slot = app.panel.as_ref().unwrap().entry_index(label);
        app.activate(Action::Choice(slot));
    }
    for primary in [true, false] {
        fixture(|dir| {
            let mut app = open(dir);
            if !primary {
                app.change_device(devices::Edit::Add("备用手机".into()));
                wait(&mut app, |a| !a.busy);
            }
            begin(&mut app);
            app.peer.as_ref().unwrap().confirm_fixture();
            let inactive = app.book.current.clone();
            let credential = app.book.connection_root(dir).unwrap().join("companion.bin");
            add(&mut app);
            app.peer.as_ref().unwrap().confirm_fixture();
            let active = app.book.current.clone();
            let files = app.transfers.clone().unwrap();
            let mut peer = connect(app.peer.as_ref().unwrap(), "companion_watch", true);
            put(
                &mut peer,
                json!({"kind":"hello","historyVersion":SYNC_VERSION,"todoVersion":SYNC_VERSION}),
            );
            assert_eq!(get(&mut peer)["reason"], "companion_ready");
            let connection = app.peer.as_ref().unwrap().connection().unwrap();
            assert!(app.reconnect.contains_key(&inactive));
            app.device_menu();
            choose(
                &mut app,
                if primary {
                    "管理我的手机"
                } else {
                    "管理备用手机"
                },
            );
            choose(&mut app, "移除手机");
            assert_eq!(app.book.current, active);
            choose(&mut app, "移除手机");
            assert!(!app.switching);
            wait(&mut app, |a| !a.busy);
            assert_eq!(app.book.current, active);
            assert!(!app.reconnect.contains_key(&inactive));
            assert!(Arc::ptr_eq(&files, app.transfers.as_ref().unwrap()));
            assert!(!credential.exists());
            assert_eq!(app.peer.as_ref().unwrap().connection(), Some(connection));
            put(&mut peer, json!({"kind":"ping"}));
            assert_eq!(get(&mut peer)["kind"], "pong");
            let book = devices::Book::read(dir).unwrap();
            assert_eq!(book.count(), 1);
            assert_eq!(book.current, active);
            assert!(!book.home_paired && !book.other_phones);
        });
    }
}

#[test]
fn restart_reopens_presence_only_for_authorized_phones() {
    fixture(|dir| {
        let mut app = open(dir);
        begin(&mut app);
        app.peer.as_ref().unwrap().confirm_fixture();
        add(&mut app);
        app.peer.as_ref().unwrap().confirm_fixture();
        let second = app.book.current.clone();
        drop(app);
        let mut app = open(dir);
        wait(&mut app, |a| {
            a.peer.is_some() && a.reconnect.contains_key("")
        });
        assert_eq!(app.book.current, second);
        let idle = &app.reconnect[""];
        assert_eq!(
            get(&mut connect(idle, "companion_watch", true))["reason"],
            "device_inactive"
        );
        let mut choose = connect(idle, "device_select", true);
        let deadline = Instant::now() + Duration::from_secs(3);
        while !app.requested_switch() {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(3));
        }
        wait(&mut app, |a| !a.busy);
        assert_eq!(get(&mut choose)["reason"], "device_selected");
        assert!(app.book.current.is_empty());
        app.activate(Action::Disconnect);
        wait(&mut app, |_| dir.join("sync.paused").is_file());
        app.change_device(devices::Edit::Switch(second.clone()));
        wait(&mut app, |a| !a.busy);
        drop(choose);
        drop(app);
        let mut again = open(dir);
        wait(&mut again, |a| a.peer.is_some());
        again.request(Command::Refresh);
        wait(&mut again, |a| !a.busy);
        assert_eq!(again.book.current, second);
        assert!(again.reconnect.is_empty());
    })
}
#[test]
fn locked_pause_marker_survives_restart_and_a_failed_grant_cannot_start_sync() {
    use std::os::windows::fs::OpenOptionsExt;
    fixture(|dir| {
        let mut a = open(dir);
        begin(&mut a);
        a.peer.as_ref().unwrap().confirm_fixture();
        // An exclusive file simulates a marker that MoveFileEx cannot replace.
        let marker = dir.join("sync.paused");
        let held = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(&marker)
            .unwrap();
        a.set_link(false);
        wait(&mut a, |a| a.book.requires_consent());
        assert!(a.peer.is_none() && !a.link_allowed);
        drop(held);
        fs::remove_file(marker).unwrap();
        drop(a);
        let mut a = open(dir);
        assert!(a.paired && a.peer.is_none() && !a.link_allowed && a.book.requires_consent());
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(dir.join("devices.bin"))
            .unwrap();
        a.set_link(true);
        assert!(a.panel.is_some());
        a.activate(Action::Choice(0));
        let until = Instant::now() + Duration::from_secs(5);
        while a.error.is_none() {
            assert!(Instant::now() < until);
            a.receive();
            thread::sleep(Duration::from_millis(3));
        }
        assert!(!a.link_allowed && a.peer.is_none() && a.book.requires_consent());
        drop(held);
        assert!(devices::Book::read(dir).unwrap().requires_consent());
        a.error = None;
        a.set_link(true);
        a.activate(Action::Choice(0));
        wait(&mut a, |a| a.peer.is_some());
        assert!(
            !a.book.requires_consent() && !devices::Book::read(dir).unwrap().requires_consent()
        );
    });
}

#[test]
fn store_failure_does_not_hold_the_rest_of_the_connection_open_as_syncing() {
    fixture(|dir| {
        let mut a = open(dir);
        begin(&mut a);
        let s = a.peer.as_ref().unwrap();
        s.confirm_fixture();
        let mut peer = connect(s, "companion_watch", true);
        put(
            &mut peer,
            json!({"kind":"hello","historyVersion":SYNC_VERSION,"todoVersion":SYNC_VERSION}),
        );
        assert_eq!(get(&mut peer)["reason"], "companion_ready");
        put(&mut peer, json!({"kind":"history_error","id":"store"}));
        put(&mut peer, json!({"kind":"ping"}));
        assert_eq!(get(&mut peer)["kind"], "pong");
        assert!(s.sync_paused(true) && !s.sync_paused(false) && !s.snapshots_confirmed());
        assert_eq!(a.link_status(), "部分同步暂停");
    })
}

#[test]
fn mixed_protocol_pauses_documents_but_not_file_transfer() {
    fixture(|dir| {
        let mut a = open(dir);
        begin(&mut a);
        let s = a.peer.as_ref().unwrap();
        s.confirm_fixture();
        let mut peer = connect(s, "companion_watch", true);
        put(
            &mut peer,
            json!({"kind":"hello","historyVersion":1,"todoVersion":SYNC_VERSION}),
        );
        let response = get(&mut peer);
        assert_eq!(response["reason"], "companion_ready");
        assert_eq!(response["historyVersion"], 0);
        assert_eq!(response["todoVersion"], 0);
        assert!(s.update_required() && s.sync_paused(true) && s.sync_paused(false));
        assert_eq!(a.link_status(), "同步需更新手机");
        assert_eq!(get(&mut connect(s, "ping", true))["reason"], "pong");
        let mut transfer = connect(s, "update_watch", true);
        assert_eq!(get(&mut transfer)["reason"], "update");
    })
}
