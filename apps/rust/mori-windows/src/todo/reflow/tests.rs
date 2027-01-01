use super::*;
use crate::{
    data::fonts,
    graphics::{Buffer, Canvas},
    todo::{model::Act, picture::Pictures, view::View},
};
use serde_json::json;
use std::time::Duration;
use windows_sys::Win32::System::Com::*;

fn frame(revision: i64, keys: &[&str]) -> Card {
    Card::read(snapshot(revision, keys)).unwrap()
}
fn snapshot(revision: i64, keys: &[&str]) -> serde_json::Value {
    let entries=keys.iter().map(|key|json!({
        "key":key,"id":key,"text":match *key{"a"=>"确认封面配色","b"=>"整理湖畔照片",_=>"发送拍摄方案"},
        "minute":match *key{"a"=>930,"c"=>1020,_=>-1},"labels":if *key=="a"{vec!["设计"]}else{Vec::new()},
        "day":"2026-12-22","canToggle":true,"rowRevision":1
    })).collect::<Vec<_>>();
    json!({"visible":true,"island":true,"revision":revision,"context":{"deviceId":"sample","generation":2},
        "data":{"paired":true,"day":"2026-12-22","dueToday":keys.len(),"total":keys.len(),"entries":entries}})
}
#[test]
fn live_board_commits_before_retiring_and_discards_cross_device_ink() {
    use crate::todo::*;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        let parent = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            crate::data::wide("STATIC").as_ptr(),
            null(),
            WS_POPUP,
            0,
            0,
            456,
            226,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        assert!(!parent.is_null());
        let child = mori_todo_create(parent);
        assert!(!child.is_null());
        let at = access(child, |h| {
            h.fixture_screen(96);
            h.screen.motion = true;
            h.receive(snapshot(1, &["a", "b", "c"]));
            let point = h
                .panel
                .hits
                .iter()
                .find(|r| r.action == Act::Toggle(0))
                .unwrap()
                .bounds
                .mid();
            ((point.0.round() as i32) | ((point.1.round() as i32) << 16)) as isize
        })
        .unwrap();
        SendMessageW(child, WM_LBUTTONDOWN, 1, at);
        SendMessageW(child, WM_LBUTTONUP, 0, at);
        let start = access(child, |h| {
            assert!(h.panel.pending.contains("a") && !h.view.has_departures());
            let serial = *h
                .bridge
                .waiting
                .iter()
                .find(|(_, v)| matches!(v, Await::Toggle(_)))
                .unwrap()
                .0;
            h.complete(serial, true, &crate::codec::encode(&json!(true)));
            let start = Instant::now();
            h.receive(snapshot(2, &["b", "c"]));
            assert!(h.view.has_departures() && !h.panel.pending.contains("a"));
            start
        })
        .unwrap();
        let height = preferred_height(child, 2).unwrap();
        assert!(visible_height(child, 2, start).unwrap() > height as f32);
        assert!(visible_height(child, 1, start).is_none());
        access(child, |h| {
            let mut changed = snapshot(3, &["c"]);
            changed["context"]["generation"] = json!(20);
            h.receive(changed);
            assert!(!h.view.resizing());
        })
        .unwrap();
        mori_todo_destroy(child);
        DestroyWindow(parent);
        CoUninitialize();
    }
}
#[test]
fn island_reflow_tracks_live_rows_and_anchors_editor() {
    unsafe {
        assert!(CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) >= 0);
    }
    {
        let mut c = Canvas::panel(912, 680, 2., &fonts()).unwrap();
        let mut p = Panel::default();
        let pics = Pictures::default();
        let mut v = View::default();
        let mut s = Screen {
            w: 456.,
            h: 340.,
            scale: 1.,
            motion: true,
        };
        let at = Instant::now();
        assert!(p.accept(frame(1, &["a", "b", "c"])));
        v.paint_at(&mut c, &mut p, &pics, s, at);
        s.h = p.preferred as f32;
        let initial = s.h;
        v.paint_at(&mut c, &mut p, &pics, s, at);
        let baseline = s.h - v.input.mid().1;
        let point = |p: &Panel, i| {
            p.hits
                .iter()
                .find(|h| h.action == Act::Toggle(i))
                .unwrap()
                .bounds
                .mid()
        };
        let first = point(&p, 0);
        let second = point(&p, 1);
        let next = frame(2, &["b", "c"]);
        v.confirmed = Some("a".into());
        v.begin_reflow(&p, &next, s, at);
        assert!(!p.accept(next));
        v.changed(&p.card);
        let mut values = vec![];
        let export = std::env::var_os("MORI_DESKTOP_TEST_FRAMES").is_some();
        let mut times = vec![0, 85, 135, 192, 244, 288];
        if export {
            times.extend((0..=288).step_by(16));
            times.sort_unstable();
            times.dedup();
        }
        for ms in times {
            let now = at + Duration::from_millis(ms);
            s.h = (2.
                * v.visible_height(p.preferred as f32, now)
                    .unwrap_or(p.preferred as f32))
            .round()
                / 2.;
            v.paint_at(&mut c, &mut p, &pics, s, now);
            let pos = point(&p, 0);
            assert_eq!(p.hit(pos.0, pos.1), Act::Toggle(0));
            if ms <= 85 {
                assert_ne!(p.hit(first.0, first.1), Act::Toggle(0));
                assert_eq!(pos, second);
            }
            assert!((s.h - v.input.mid().1 - baseline).abs() < 1.);
            if [0, 85, 135, 192, 244, 288].contains(&ms) {
                values.push((s.h, pos.1));
            }
            if export {
                let mut image = unsafe { Buffer::alloc(912, (s.h * 2.) as i32).unwrap() };
                c.blit(image.dc);
                image.fixture_frame(&format!("todo-motion-{ms}.png"));
            }
        }
        assert!(initial > s.h && values[0].0 == initial);
        assert!(values[2..]
            .windows(2)
            .all(|w| w[1].0 < w[0].0 && w[1].1 < w[0].1));
        assert!(!v.resizing());
        println!("island (height, next checkbox) {values:?}");
        // The last remaining task may be shorter than the empty state.
        let next = frame(3, &["c"]);
        let now = at + Duration::from_secs(1);
        v.begin_reflow(&p, &next, s, now);
        p.accept(next);
        v.changed(&p.card);
        v.paint_at(&mut c, &mut p, &pics, s, now);
        let mid = now + Duration::from_millis(120);
        s.h = v.visible_height(p.preferred as f32, mid).unwrap();
        v.paint_at(&mut c, &mut p, &pics, s, mid);
        let previous = s.h;
        let next = frame(4, &[]);
        v.begin_reflow(&p, &next, s, mid);
        p.accept(next);
        v.changed(&p.card);
        v.paint_at(&mut c, &mut p, &pics, s, mid);
        assert_eq!(v.visible_height(p.preferred as f32, mid), Some(previous));
        assert!(!p
            .hits
            .iter()
            .any(|hit| matches!(hit.action, Act::Toggle(_))));
        s.motion = false;
        v.paint_at(&mut c, &mut p, &pics, s, mid);
        assert!(!v.resizing() && !v.anim.playing);
    }
    unsafe {
        CoUninitialize();
    }
}
