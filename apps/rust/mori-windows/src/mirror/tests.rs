use super::session::*;
use serde_json::{json, Value};
fn configure(s: &Session, g: i32, resume: i64) {
    let v = json!({"width":160,"height":96,"generation":g,"clockBase":wall(),"fps":8,"control":true,"pointer":true,"keyboard":true,"audio":true,"freshResume":true,"resume":resume});
    s.receive(1, 0, v.to_string().into_bytes()).unwrap()
}
fn editor(s: &Session, probe: &Value, token: &str) {
    let v = json!({"type":"input_state","generation":probe["generation"],"probe":probe["probe"],"ready":true,"token":token});
    s.receive(6, 0, v.to_string().into_bytes()).unwrap()
}
#[test]
fn keyboard_pointer_and_capture_grants_expire_independently() {
    let s = Session::new();
    configure(&s, 3, 0);
    let probe = {
        let mut c = s.state.lock().unwrap();
        c.focus(true);
        assert!(!c.can_input());
        c.presented(2);
        assert!(!c.can_input());
        c.presented(3);
        assert!(c.can_input());
        c.output().unwrap()
    };
    editor(&s, &probe, "abc");
    {
        let mut c = s.state.lock().unwrap();
        c.edit("commit", "工作📝", "", false, false);
        let msg = c.output().unwrap();
        assert_eq!(msg["kind"], "input_edit");
        assert_eq!(msg["inputToken"], "abc");
        c.edit("key", "", "backspace", false, false);
        assert!(c.output().is_none());
        c.focus(false);
        c.focus(true);
    }
    editor(&s, &probe, "stale");
    let mut c = s.state.lock().unwrap();
    assert!(!c.ready);
    assert_eq!(c.output().unwrap()["kind"], "input_probe");
    c.pointer("down", 1.01, 0.);
    assert!(c.output().is_none());
    c.pointer("down", 0.2, 0.6);
    c.pointer("move", 0.3, 0.8);
    c.pointer("move", 0.6, 0.9);
    c.pointer("up", 0.7, 1.);
    assert_eq!(c.output().unwrap()["phase"], "down");
    assert_eq!(c.output().unwrap()["x"], 0.6);
    assert_eq!(c.output().unwrap()["phase"], "up");
    let probe = c.output().unwrap();
    drop(c);
    editor(&s, &probe, "new");
    s.state
        .lock()
        .unwrap()
        .edit("commit", "draft", "", false, false);
    s.receive(5, 0, br#"{"control":false}"#.to_vec()).unwrap();
    assert!(s.state.lock().unwrap().output().is_none());
    s.receive(8, 0, vec![1]).unwrap();
    configure(&s, 3, 0);
    assert_eq!(s.state.lock().unwrap().suspended, 1);
    configure(&s, 4, 0);
    {
        let mut c = s.state.lock().unwrap();
        c.presented(4);
        assert!(c.can_input());
        c.pause(true);
        assert!(!c.can_input());
        c.pause(false);
    }
    configure(&s, 4, 0);
    assert!(!s.state.lock().unwrap().can_input());
    configure(&s, 5, 1);
    let mut c = s.state.lock().unwrap();
    c.presented(5);
    assert!(c.can_input());
}

#[test]
fn typing_merge_does_not_cross_newlines_editors_or_cancel_a_scroll() {
    let s = Session::new();
    configure(&s, 3, 0);
    let probe = {
        let mut state = s.state.lock().unwrap();
        state.focus(true);
        state.presented(3);
        state.output().unwrap()
    };
    editor(&s, &probe, "first");
    let mut state = s.state.lock().unwrap();
    let target = state.paste_target().unwrap();
    state.commit_to(target, "项目").unwrap();
    state.commit_to(target, "📌").unwrap();
    state.edit("enter", "", "", true, false);
    state.commit_to(target, "第二行").unwrap();
    let first = state.output().unwrap();
    assert_eq!(first["text"], "项目📌");
    drop(state);
    let ack = json!({"type":"input_result","request":first["request"],"reason":"submitted"});
    s.receive(6, 0, ack.to_string().into_bytes()).unwrap();
    let command = s.state.lock().unwrap().output().unwrap();
    assert_eq!(command["op"], "enter");
    assert_eq!(command["shift"], true);
    editor(&s, &probe, "second");
    let mut state = s.state.lock().unwrap();
    assert!(state.commit_to(target, "迟到的输入").is_err());
    assert!(state.output().is_none());
    let next = state.paste_target().unwrap();
    assert_ne!(next, target);
    let epoch = state.epoch;
    state.swipe(0.5, 0.5, 0.5, 0.6, 70);
    assert_eq!(state.output().unwrap()["kind"], "gesture");
    let p = state.output().unwrap();
    drop(state);
    let protected = json!({"type":"input_state","generation":3,"probe":p["probe"],"ready":false,"reason":"protected_editor"});
    s.receive(6, 0, protected.to_string().into_bytes()).unwrap();
    let state = s.state.lock().unwrap();
    assert!(state.paste_target().is_err());
    assert_eq!(state.epoch, epoch);
}

#[test]
fn hidden_native_window_presents_only_current_generation() {
    let s = std::sync::Arc::new(Session::new());
    configure(&s, 7, 0);
    let fixture = include_bytes!("../../../../../tests/fixtures/mirror-grid.mp4");
    let find = |s: &[u8]| fixture.windows(4).position(|v| v == s).unwrap();
    let mut p = find(b"avcC") + 10;
    let mut config = vec![];
    for i in 0..2 {
        if i != 0 {
            p += 1
        }
        let n = u16::from_be_bytes(fixture[p..p + 2].try_into().unwrap()) as usize;
        p += 2;
        config.extend([0, 0, 0, 1]);
        config.extend_from_slice(&fixture[p..p + n]);
        p += n;
    }
    s.receive(2, 0, config).unwrap();
    let mut p = find(b"mdat") + 12;
    super::window::spawn(
        s.clone(),
        std::env::temp_dir().join(format!("mori-test-{}", id())),
    )
    .unwrap();
    for i in 0..8 {
        let n = u32::from_be_bytes(fixture[p..p + 4].try_into().unwrap()) as usize;
        p += 4;
        let mut data = vec![0, 0, 0, 1];
        data.extend_from_slice(&fixture[p..p + n]);
        p += n;
        s.receive(if i == 0 { 4 } else { 3 }, i * 125000, data)
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(18))
    }
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while s.alive() && s.state.lock().unwrap().displayed != 7 && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(10))
    }
    let visible = s.state.lock().unwrap().displayed;
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SendMessageTimeoutW, SMTO_ABORTIFHUNG, WM_DISPLAYCHANGE,
        };
        let hwnd = s.hwnd.load(std::sync::atomic::Ordering::Acquire);
        assert_ne!(hwnd, 0);
        assert_ne!(
            SendMessageTimeoutW(
                hwnd as _,
                WM_DISPLAYCHANGE,
                32,
                0,
                SMTO_ABORTIFHUNG,
                1500,
                std::ptr::null_mut()
            ),
            0
        );
    }
    assert_eq!(s.state.lock().unwrap().displayed, visible);
    s.receive(8, 0, vec![2]).unwrap();
    assert_eq!(s.state.lock().unwrap().displayed, 0);
    s.end();
    assert_eq!(visible, 7, "native video output was not published")
}
