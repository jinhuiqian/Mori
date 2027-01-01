use super::*;
use windows_sys::Win32::UI::Controls::{EM_CHARFROMPOS, EM_POSFROMCHAR};

#[test]
fn mouse_completion_and_back_preserve_only_the_public_query() {
    use crate::model::{Scope, Source};
    unsafe {
        let root = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            wide("STATIC").as_ptr(),
            null(),
            WS_POPUP,
            0,
            0,
            840,
            446,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        assert!(!root.is_null());
        let mut h = Host::attach(root, false, None).unwrap();
        h.session.visible = true;
        h.session.active = true;
        h.session.standalone = true;
        h.view.workspace = crate::data::Workspace {
            device_id: Some("test".into()),
            generation: Some(1),
            ..Default::default()
        };
        h.view.model.replace(|s|matches!(s,Source::Favorite{..}),crate::data::favorites(&serde_json::json!({"items":[
            {"id":"demo","kind":"text","title":"常用地址","content":"项目进度更新","updatedAt":1}
        ]})));
        h.set_text("项目");
        h.changed();
        h.paint_back();
        let hit = h
            .view
            .hits
            .iter()
            .find(|p| matches!(p.a, Act::Complete(_)))
            .expect("clickable completion");
        let (x, y) = hit.b.mid();
        h.left_down(x, y);
        h.left_up(x, y);
        assert_eq!(caption(h.primary), "项目进度更新");
        for scope in [Scope::Clipboard, Scope::Todo] {
            h.scope(scope);
            assert!(caption(h.primary).is_empty());
            h.set_text("临时私有内容");
            h.changed();
            h.back();
            assert_eq!(caption(h.primary), "项目进度更新");
            assert_eq!(h.view.model.scope, Scope::Global);
            assert!(h.session.global_query.is_empty());
        }
        h.scope(Scope::Todo);
        h.clear_session();
        assert!(h.session.global_query.is_empty());
        drop(h);
        DestroyWindow(root);
    }
}

#[test]
fn native_launcher_input_follows_the_painted_text() {
    unsafe {
        let root = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            wide("STATIC").as_ptr(),
            null(),
            WS_POPUP,
            0,
            0,
            840,
            446,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        assert!(!root.is_null());
        let mut host = Host::attach(root, false, None).unwrap();
        host.session.visible = true;
        host.session.active = true;
        let edit = host.primary;
        let mut measurements = 0;
        let mut maximum = 0;
        for dpi in [1.0, 1.25, 1.5, 2.0] {
            host.resize((840. * dpi) as i32, (446. * dpi) as i32, dpi);
            for value in [
                "合同AI 2027年预算",
                "Mori Setup · Office #210 王经理",
                "文档-2026/12/26-ReviewNotes v3",
                "计划 ☀ 现场😀",
            ] {
                SetWindowTextW(edit, wide(value).as_ptr());
                host.changed();
                host.paint_back();
                let chars = value.encode_utf16().count();
                let stops = host
                    .gfx
                    .input_stops(host.view.input, value, 17. * host.view.text_scale)
                    .unwrap();
                let layer = EDIT_LAYER.get();
                assert!(layer.control == edit && layer.overlay && layer.stops == Some(stops));
                for (i, x) in stops.iter().copied().take(chars + 1).enumerate() {
                    if x < 0 {
                        continue;
                    }
                    let native = SendMessageW(edit, EM_POSFROMCHAR, i, 0) as i16 as i32;
                    if native >= 0 {
                        maximum = maximum.max((native - x).abs());
                    }
                    let point = x as isize | ((layer.h / 2) as isize) << 16;
                    let corrected = layer.pointer(edit, point);
                    let hit = SendMessageW(edit, EM_CHARFROMPOS, 0, corrected) as u16 as usize;
                    assert_eq!(hit, i, "{value} at {dpi}x, boundary={x}");
                    measurements += 1;
                }
                if value.ends_with("😀") {
                    assert_eq!(stops[chars - 1], -1)
                }
            }
        }
        eprintln!(
            "raw position error up to {maximum}px, {measurements} native click targets checked"
        );
        assert!(measurements > 250);
        host.view.composing = true;
        host.paint_back();
        assert!(EDIT_LAYER.get().stops.is_none());
        host.view.composing = false;
        let long = "文".repeat(70);
        SetWindowTextW(edit, wide(&long).as_ptr());
        host.changed();
        host.paint_back();
        assert!(EDIT_LAYER.get().stops.is_none());
        assert!(host
            .gfx
            .input_stops(host.view.input, "abc العربية", 17.)
            .is_none());
        drop(host);
        DestroyWindow(root);
    }
}

#[test]
fn quick_scoped_reads_coalesce_waiting_text_and_release_the_hint() {
    use crate::model::Scope;
    use serde_json::json;
    unsafe {
        let root = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            wide("STATIC").as_ptr(),
            null(),
            WS_POPUP,
            0,
            0,
            840,
            446,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        assert!(!root.is_null());
        let mut h = Host::attach(root, false, None).unwrap();
        h.session.visible = true;
        h.session.active = true;
        h.session.standalone = true;
        h.view.workspace = crate::data::Workspace {
            device_id: Some("local".into()),
            generation: Some(9),
            ..Default::default()
        };
        h.view.model.scope = Scope::Clipboard;
        h.query("项".into(), true);
        h.query("项目".into(), true);
        assert_eq!(h.session.out.len(), 1);
        let first = h.session.out.pop_front().unwrap();
        assert_eq!(
            crate::codec::decode(&first.bytes).unwrap()["arguments"]["query"],
            "项目"
        );
        for next in ["项目排", "项目排期", "项目排期表"] {
            h.query(next.into(), true)
        }
        assert!(h.session.out.is_empty());
        h.paint_back();
        assert!(h.view.searching_after.is_some());
        h.reply(
            first.serial,
            json!({"ok":true,"result":{"items":[{"title":"obsolete"}]}}),
        );
        assert!(h.view.model.rows.is_empty());
        assert_eq!(h.session.out.len(), 1);
        let last = h.session.out.pop_front().unwrap();
        assert_eq!(
            crate::codec::decode(&last.bytes).unwrap()["arguments"]["query"],
            "项目排期表"
        );
        h.reply(last.serial, json!({"ok":true,"result":{"items":[]}}));
        h.paint_back();
        assert!(!h.view.pending_files && h.view.searching_after.is_none());
        h.view.model.scope = Scope::Todo;
        h.query("明天".into(), true);
        let pending = h.session.out.pop_front().unwrap();
        h.query("明天开会".into(), true);
        h.view.model.scope = Scope::Global;
        h.query("普通搜索".into(), true);
        h.reply(pending.serial, json!({"ok":true,"result":{"items":[]}}));
        assert!(h.session.out.is_empty());
        h.session.long_favorites = true;
        h.query("较长的收藏内容".into(), true);
        h.paint_back();
        assert!(h.view.searching_after.is_some());
        let body = h.session.out.pop_front().unwrap();
        h.reply(body.serial, json!({"ok":true,"result":[]}));
        h.paint_back();
        assert!(h.view.searching_after.is_none());
        drop(h);
        DestroyWindow(root);
    }
}

#[test]
fn environment_focus_preserves_the_draft_and_list_position() {
    unsafe {
        let root = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            wide("STATIC").as_ptr(),
            null(),
            WS_POPUP,
            0,
            0,
            840,
            446,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        assert!(!root.is_null());
        let mut host = Host::attach(root, false, None).unwrap();
        host.session.visible = true;
        host.session.active = true;
        host.resize(840, 446, 1.);
        for id in ["资料 A", "资料 B"] {
            host.view.model.add(crate::model::Entry {
                id: id.into(),
                name: id.into(),
                ..Default::default()
            });
        }
        SetWindowTextW(host.primary, wide("资料").as_ptr());
        host.changed();
        host.paint_back();
        let point = |h: &Host, n: usize| {
            h.view
                .hits
                .iter()
                .find(|v| v.a == Act::Open(h.view.model.rows[n]))
                .unwrap()
                .b
                .mid()
        };
        let (_, a) = point(&host, 0);
        let (_, b) = point(&host, 1);
        host.right_up(340., a);
        host.paint_back();
        host.right_up(72., b);
        assert_eq!(
            host.view.menu.as_ref().unwrap().target,
            Some(host.view.model.rows[1])
        );
        let menu_point = host
            .view
            .hits
            .iter()
            .find(|v| v.a == Act::MenuItem(0))
            .unwrap()
            .b
            .mid();
        host.right_up(menu_point.0, menu_point.1);
        assert!(host.view.menu.is_none() && host.session.busy.is_none());
        assert_eq!(caption(host.primary), "资料");
        host.view.page = Page::Environments;
        host.view.environments = (0..18)
            .map(|n| crate::data::Environment {
                id: format!("env:{n}"),
                name: format!("研发工作区 {n}"),
                count: 4,
                pages: 2,
            })
            .collect();
        host.view.scroll = 320.;
        host.paint_back();
        let actions = host
            .view
            .hits
            .iter()
            .filter_map(|v| match v.a {
                Act::EnvMore(i) if v.b.h >= 24. => Some((i, v.b.mid())),
                _ => None,
            })
            .collect::<Vec<_>>();
        let (first, p) = actions[0];
        let (last, q) = *actions.last().unwrap();
        host.left_down(p.0, p.1);
        host.left_up(p.0, p.1);
        host.paint_back();
        assert!(host
            .view
            .menu
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .any(|v| v.2 == Act::EnvShortcut(first)));
        host.left_down(q.0, q.1);
        host.left_up(q.0, q.1);
        host.paint_back();
        assert!(host
            .view
            .menu
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .any(|v| v.2 == Act::EnvShortcut(last)));
        host.back();
        host.execute(Act::EnvEdit(7));
        let id = host.session.busy.unwrap();
        host.reply(id,serde_json::json!({"ok":true,"result":{"draft":"test","name":"研发工作区 7","windows":[{"browser":true,"name":"Edge"}]}}));
        host.paint_back();
        assert_eq!(host.view.hit(145., 89.), Act::Extra(0));
        host.execute(Act::Extra(0));
        let preceding = "https://example.org/a\r\nhttps://example.org/b\r\n";
        let bad = "https://example.org/?token=invalid";
        SetWindowTextW(
            host.edit,
            wide(&format!("{preceding}{bad}\r\nhttps://example.org/final")).as_ptr(),
        );
        host.changed();
        host.execute(Act::Expand(0));
        host.execute(Act::EnvSave);
        assert!(host.session.busy.is_none() && host.view.env_apps[0].0.expanded);
        assert_eq!(host.view.url_index, Some(0));
        let mut start = 0u32;
        let mut end = 0u32;
        SendMessageW(
            host.edit,
            EM_GETSEL,
            &mut start as *mut _ as usize,
            &mut end as *mut _ as isize,
        );
        assert_eq!(
            (start, end),
            (preceding.len() as u32, (preceding.len() + bad.len()) as u32)
        );
        assert!(!host.view.status.contains(bad));
        let links = "https://example.org/a\r\nhttps://example.org/b";
        SetWindowTextW(host.edit, wide(links).as_ptr());
        host.changed();
        assert!(host.key(VK_ESCAPE, false));
        assert!(host.view.url_index.is_none() && host.view.page == Page::Editing);
        assert_eq!(host.view.env_apps[0].0.extra.as_deref(), Some(links));
        assert_eq!(host.view.edit_name, "研发工作区 7");
        assert!(host.key(VK_ESCAPE, false));
        assert!(host.view.page == Page::Environments);
        assert_eq!(host.view.scroll, 320.);
        drop(host);
        DestroyWindow(root);
    }
}
