//! Same synthetic catalog and dimensions as the last Flutter launcher.
//! No desktop window, global shortcuts or user history are required.
use super::*;
use crate::{data, model::Source};
use serde_json::json;

fn catalog() -> Model {
    let mut model = Model::new();
    let mut entries = Vec::new();
    let mut pins = Vec::new();
    let mut recent = Vec::new();
    for (i, (key, name)) in [
        ("display", "显示设置"),
        ("bluetooth", "蓝牙"),
        ("wifi", "Wi-Fi"),
        ("sound", "声音设置"),
        ("network", "网络与 Internet"),
        ("personalization", "个性化"),
        ("updates", "Windows 更新"),
        ("storage", "存储设置"),
        ("date", "日期和时间"),
        ("mouse", "鼠标设置"),
        ("taskbar", "任务栏"),
        ("background", "桌面背景"),
        ("apps", "已安装的应用"),
        ("colors", "颜色与深浅模式"),
        ("screenshot", "截图"),
        ("ocr", "识别文字"),
        ("send", "发送文件"),
        ("library", "手机相册"),
        ("clipboard", "剪贴板"),
        ("todo", "待办"),
        ("devices", "连接手机"),
        ("mirror", "手机投屏"),
        ("inbox", "接收文件夹"),
        ("settings", "Mori 设置"),
        ("translate", "翻译文本"),
        ("favorites", "收藏夹"),
    ]
    .into_iter()
    .enumerate()
    {
        let command = i >= 14;
        let id = format!("{}:{key}", if command { "command" } else { "system" });
        entries.push(json!({"id":id,"name":name,"keywords":key,
            "kind":if command{"app"}else{"setting"},"action":if command{key}else{""}}));
        if i < 5 {
            recent.push(id)
        } else {
            pins.push(id)
        }
    }
    model.catalog(json!({"hasPhone":true,"writable":true,"recent":recent,"pinned":pins,"hidden":[],"entries":entries}));
    model.replace(|s|matches!(s,Source::Favorite{..}),data::favorites(&json!({"items":[
        {"id":"private","kind":"text","title":"我的笔记","sensitive":true},
        {"id":"terms","kind":"text","title":"我的笔记","categoryName":"常用文字","content":"随手记下的想法和常用链接。","updatedAt":1712000000000_i64}
    ]})));
    model
}
fn frame(v: &mut View, c: &mut Canvas, name: &str, now: Instant) {
    v.draw(c, now);
    assert_eq!((v.w, v.h), (840., 446.));
    let Some(dir) = std::env::var_os("MORI_DESKTOP_TEST_FRAMES") else {
        return;
    };
    let file =
        std::fs::File::create(std::path::PathBuf::from(dir).join(format!("launcher-{name}.png")))
            .unwrap();
    let mut encoder = png::Encoder::new(file, 840, 446);
    encoder.set_color(png::ColorType::Rgba);
    let mut pixels = c.snapshot().unwrap().to_owned();
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&pixels)
        .unwrap();
}

#[test]
fn ambiguous_files_keep_a_distinguishing_parent() {
    let dirs = [
        (0, "合同.xlsx", r"C:\工作区\客户甲\季度资料\已签署\归档"),
        (1, "合同.xlsx", r"C:\工作区\客户乙\季度资料\已签署\归档"),
        (2, "文件.txt", r"C:\资料"),
        (3, "清单.md", r"D:\办公\归档"),
        (4, "清单.md", r"E:\办公\归档"),
    ];
    let keys = distinct_folders(dirs.into_iter());
    assert_eq!(keys[&0], "客户甲");
    assert_eq!(keys[&1], "客户乙");
    assert!(!keys.contains_key(&2));
    assert_eq!(keys[&3], "D:");
    assert_eq!(keys[&4], "E:");
}
#[test]
fn launcher_shows_distant_terms_only_in_the_current_public_or_private_scope() {
    use windows_sys::Win32::System::Com::*;
    unsafe {
        assert!(CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) >= 0);
    }
    {
        let mut c = Canvas::new(840, 446, 1., &data::fonts()).unwrap();
        let mut view = View::new(catalog(), vec![], false);
        let body = format!(
            "提交方式\n请在周四前确认合同条款。\n{}\n最终交付前请陈经理复核原件。",
            "附件会另行送达。".repeat(28)
        );
        view.model.replace(|s|matches!(s,Source::Favorite{..}),data::favorites(&json!({"items":[
            {"id":"public","kind":"text","title":"项目签署 · 交付前确认","content":body,"updatedAt":42},
            {"id":"secret","kind":"text","title":"不可见","content":body,"updatedAt":43,"sensitive":true},
            {"id":"second","kind":"text","title":"合同复核记录","content":"请核对采购总额和交期后签字。","updatedAt":44}
        ]})));
        view.size(840., 446.);
        view.change_query("合同 复核".into());
        let i = view.model.map["fav:public"];
        let &(a, b) = view.model.body_hits.get(&i).unwrap();
        let line = crate::model::excerpt_window(&view.model.items[i].content, a, b);
        assert!(line.contains("合同") && line.contains("复核") && line.contains(" … "));
        let now = Instant::now();
        frame(&mut view, &mut c, "public-hits", now);
        assert!(!view.model.map.contains_key("fav:secret"));
        assert_eq!(view.model.rows.len(), 2);
        assert_eq!(view.matches.for_label(&line).len(), 2);
        assert_eq!(view.model.items[i].content, body);
        view.model.scope = Scope::Clipboard;
        // Committing input retires the preceding private search. Supply
        // this query's rows only after that invalidation, as the host does.
        view.change_query("复核 合同".into());
        assert!(view.model.rows.is_empty());
        view.model.replace(
            |s| matches!(s, Source::Workspace { .. }),
            data::records(
                &json!({"rows":[
                    {"id":"private-clip","title":line,"at":1766400000000u64},
                    {"id":"another","title":"合同复核意见已发送给项目组","at":1766399100000u64}
                ]}),
                Scope::Clipboard,
            ),
        );
        assert!(view.model.body_hits.is_empty());
        assert_eq!(view.model.rows.len(), 2);
        assert!(!line.contains("附件会另行") && line.contains("最终交付前"));
        view.can_paste = "文档".into();
        frame(&mut view, &mut c, "scoped-hits", now);
        assert_eq!(view.hit(400., 85.), Act::Open(view.model.rows[0]));
        assert_eq!(view.hit(804., 85.), Act::Paste(view.model.rows[0]));
        let second = view.model.rows[1];
        assert_eq!(view.hit(804., 144.), Act::Paste(second));
        view.hovering(Act::Open(second), now);
        view.draw(&mut c, now);
        assert_eq!(view.hit(804., 144.), Act::Paste(second));
        assert_eq!(view.hit(405., 144.), Act::Open(second));
        view.can_paste.clear();
        view.draw(&mut c, now);
        assert!(view.hits.iter().all(|v| !matches!(v.a, Act::Paste(_))));
        view.reset();
        assert!(!view.matches.active());
        view.change_query("合同".into());
        assert!(view
            .model
            .rows
            .iter()
            .all(|i| view.model.items[*i].kind != "clipboard"));
    }
    unsafe {
        CoUninitialize();
    }
}
#[test]
fn environment_tab_action_is_separate_from_expanding_or_excluding_a_window() {
    use windows_sys::Win32::System::Com::*;
    unsafe {
        assert!(CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) >= 0);
    }
    {
        let mut v = View::new(catalog(), vec![], false);
        let mut c = Canvas::new(840, 446, 1., &data::fonts()).unwrap();
        v.size(840., 446.);
        v.reset();
        v.page = Page::Editing;
        v.edit_name = "项目跟进".into();
        v.env_apps = vec![(
            Placement {
                name: "Microsoft Edge".into(),
                display: "DISPLAY2".into(),
                browser: true,
                expanded: true,
                work_width: 1920,
                work_height: 1080,
                width: 1440,
                height: 920,
                pages: ["需求清单", "工时统计", "版本记录", "项目看板", "验收安排"]
                    .iter()
                    .enumerate()
                    .map(|(index, title)| data::BrowserPage {
                        index,
                        title: (*title).into(),
                        active: index == 3,
                        address: format!("https://example.org/work/{index}"),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            },
            true,
        )];
        frame(&mut v, &mut c, "env-tabs", Instant::now());
        let at = v
            .hits
            .iter()
            .find(|v| v.a == Act::PickTabs(0, false))
            .unwrap()
            .b
            .mid();
        assert_eq!(v.hit(at.0, at.1), Act::PickTabs(0, false));
        assert_eq!(v.hit(132., 89.), Act::Expand(0));
        v.env_apps[0].0.choose_tabs(false);
        assert_eq!(v.env_apps[0].0.selection()["pages"], json!([3]));
        v.draw(&mut c, Instant::now());
        assert_eq!(v.hit(at.0, at.1), Act::PickTabs(0, true));
        let p = &mut v.env_apps[0].0;
        p.choose_tabs(true);
        assert_eq!(p.selection()["pages"], json!([0, 1, 2, 3, 4]));
        p.extra = Some("https://example.org/supplement".into());
        assert!(p.tab_choice().is_none());
        p.pages[3].omitted = true;
        assert_eq!(p.start_tab(), Some(4));
        assert_eq!(
            p.selection()["extra"],
            json!(["https://example.org/supplement"])
        );
    }
    unsafe { CoUninitialize() }
}

#[test]
fn quick_lookup_dated_duplicates_preserve_the_pointed_file_and_path() {
    use windows_sys::Win32::System::Com::*;
    unsafe {
        assert!(CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) >= 0);
    }
    {
        let mut c = Canvas::new(840, 446, 1., &data::fonts()).unwrap();
        let mut view = View::new(catalog(), vec![], false);
        view.size(840., 446.);
        view.change_query("我的笔记".into());
        let files=[("older","客户甲",1798000000000_i64),("new","客户乙",1798003600000_i64)]
            .map(|(id,client,time)| {
                let parent=format!(r"D:\团队\{client}\复核\已签署");
                json!({"id":id,"name":"我的笔记.docx","directory":parent,"path":format!(r"{parent}\我的笔记.docx"),"modifiedAt":time})
            });
        view.model.replace(
            |s| matches!(s, Source::File { .. }),
            data::files(&json!({"rows":files}), "same"),
        );
        view.update_paths();
        let now = Instant::now();
        let index = view.model.rows[1];
        assert_eq!(view.model.items[index].server_id, "new");
        assert!(view.modified[&index].contains(':'));
        assert_eq!(view.extra[&index], "客户乙");
        view.hovering(Act::Open(index), now);
        frame(&mut view, &mut c, "files-dated", now);
        let path = view.model.items[index].target.clone();
        let fav = data::favorites(&json!({"items":[{"kind":"file","id":"fav","filePath":path,
            "title":"我的笔记","fileName":"我的笔记.docx","updatedAt":8}]}));
        view.model.replace(|_| false, fav);
        let active = view.model.active.unwrap();
        assert_eq!(view.model.items[active].server_id, "new");
        assert_eq!(
            view.model
                .rows
                .iter()
                .filter(|&&i| view.model.items[i].target == path)
                .count(),
            1
        );
        view.model.change("我的笔记".into());
        assert!(view
            .model
            .rows
            .iter()
            .any(|&i| view.model.items[i].server_id == "fav"));
        let path = r"D:\客户乙\已签署";
        let w = c.measure(path, 12., 400) + 2.;
        assert_eq!(
            short_path(&mut c, path, "  ·  2026/12/26", None, w, 12.),
            path
        );
    }
    unsafe {
        CoUninitialize();
    }
}

#[test]
fn launcher_retains_each_spring_through_a_sweep_and_edit_reversal() {
    let mut v = View::new(catalog(), vec![], false);
    v.reset();
    let at = Instant::now();
    let a = v.model.map["system:display"];
    let b = v.model.map["system:storage"];
    let c = v.model.map["system:bluetooth"];
    v.choose(b, at);
    let turn = at + Duration::from_millis(23);
    let values = [a, b, c].map(|i| v.tile_scale(i, turn));
    assert!(values[0] > 1. && values[0] < 1.07 && values[1] > 1. && values[1] < 1.07);
    v.choose(c, turn);
    assert_eq!(values, [a, b, c].map(|i| v.tile_scale(i, turn)));
    let edit = turn + Duration::from_millis(18);
    let before = v.tile_scale(b, edit);
    v.toggle_editing(edit);
    assert_eq!(v.tile_scale(b, edit), before);
    let reverse = edit + Duration::from_millis(40);
    let before = v.tile_scale(b, reverse);
    v.toggle_editing(reverse);
    assert_eq!(v.tile_scale(b, reverse), before);
    let settled = reverse + Duration::from_millis(160);
    assert_eq!(v.tile_scale(b, settled), 1.);
    assert_eq!(v.tile_scale(c, settled), 1.07);
    assert!(!v.animating(settled));
}

#[test]
fn launcher_layout_preserves_geometry_selection_and_private_scopes() {
    use windows_sys::Win32::System::Com::*;
    unsafe {
        assert!(CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) >= 0);
    }
    {
        let mut c = Canvas::new(840, 446, 1., &data::fonts()).unwrap();
        let mut v = View::new(catalog(), vec![], false);
        let name = "已安装的应用";
        let w = v.cell() - 5.;
        let measured = c.measure(name, 14., 400);
        let (size, width) = fit_tile(&mut c, name, measured, w, 14., 400);
        assert_eq!(c.wrapped_lines(name, width, size, 400), Some(1));
        v.size(840., 446.);
        v.reset();
        let t = Instant::now();
        frame(&mut v, &mut c, "light", t);
        let first = v.model.map["system:display"];
        assert_eq!(v.hit(55., 120.), Act::Open(first));
        v.palette = Palette::new(true);
        frame(&mut v, &mut c, "dark", t);
        v.palette = Palette::new(false);
        let tile = v.model.map["system:storage"];
        v.hovering(Act::Open(tile), t);
        assert!(v.animating(t + Duration::from_millis(70)));
        let settled = t + Duration::from_millis(200);
        assert!(!v.animating(settled));
        frame(&mut v, &mut c, "hover", settled);
        v.toggle_editing(t);
        assert!(v.animating(t + Duration::from_millis(70)));
        assert!(!v.animating(settled));
        v.hovered = Act::None;
        frame(&mut v, &mut c, "edit", settled);
        v.toggle_editing(t);
        v.model.turn(2, 1);
        frame(&mut v, &mut c, "page", settled);
        let bt = v.model.map["system:bluetooth"];
        v.choose(bt, t);
        v.request_menu(Some(bt), 141., 120.);
        assert!(v
            .menu
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .all(|(_, _, act)| *act != Act::Refresh));
        frame(
            &mut v,
            &mut c,
            "menu",
            Instant::now() + Duration::from_millis(210),
        );
        v.request_menu(None, 200., 356.);
        assert_eq!(v.menu.as_ref().unwrap().rows[0].2, Act::Refresh);
        v.request_menu(Some(usize::MAX), 141., 120.);
        assert!(v.menu.is_none());
        v.reduce_motion = true;
        v.toggle_editing(t);
        assert!(!v.animating(t));
        v.toggle_editing(t);
        v.reduce_motion = false;
        v.change_query("我的笔记".into());
        let rows=[("work","我的笔记.docx",r"D:\文档\工作"),("personal","我的笔记.docx",r"D:\文档\个人"),
            ("pdf","我的笔记附件.pdf",r"D:\下载"),("folder","我的笔记归档",r"D:\文档")].map(|(id,name,dir)|json!({
            "id":id,"name":name,"directory":dir,"path":format!(r"{dir}\{name}"),"isDirectory":id=="folder"}));
        v.model.replace(
            |s| matches!(s, Source::File { .. }),
            data::files(&json!({"rows":rows}), "test"),
        );
        v.update_paths();
        frame(&mut v, &mut c, "search", settled);
        assert_eq!(v.model.rows.len(), 5);
        assert!(v.model.items.iter().all(|i| !i.sensitive));
        let second = v.model.rows[1];
        assert_eq!(v.hit(810., 143.), Act::Copy(second));
        assert_eq!(v.hit(810., 251.), Act::Open(v.model.rows[3]));
        v.hovering(Act::Open(second), t);
        v.draw(&mut c, settled);
        assert_eq!(v.hit(810., 143.), Act::Copy(second));
        assert_eq!(
            v.tab_target(Some(Act::Open(second)), false),
            Some(Act::Copy(second))
        );
        assert_eq!(
            v.tab_target(Some(Act::Copy(second)), false),
            Some(Act::Open(v.model.rows[2]))
        );
        assert_eq!(v.tip_at(100., 143.), None);
        v.model.more_files = true;
        v.size(840., 200.);
        v.draw(&mut c, settled);
        assert_eq!(v.hit(790., 165.), Act::None);
        assert_eq!(v.hit(420., 165.), Act::More);
        assert!(!v
            .hits
            .iter()
            .any(|h| matches!(h.a, Act::Open(_) | Act::Copy(_)) && h.b.y + h.b.h > 160.));
        v.scroll_by(2_000.);
        assert_eq!(v.hit(810., 143.), Act::None);
        assert_eq!(v.model.active, v.model.rows.last().copied());
        v.scroll_by(-2_000.);
        assert_eq!(v.model.active, v.model.rows.first().copied());
        v.size(840., 446.);
        assert!(v.hits.iter().all(|h| h.b.h > 0. && h.b.w > 0.));
        let managed = data::favorites(
            &json!({"items":[{"id":"copy","kind":"file","managed":true,"title":"报价单","filePath":r"C:\MoriData\Favorites\files\random\报价.xlsx","fileName":"报价.xlsx","lastUsedAt":400}]}),
        );
        assert_eq!(managed[0].preview(), "报价.xlsx");
        v.reset();
        v.page = Page::Translate;
        frame(&mut v, &mut c, "translate", settled);
        assert!(!v.hits.iter().any(|v| v.a == Act::Translate));
        v.translation = "Could you send me the updated proposal?".into();
        v.language = 2;
        frame(&mut v, &mut c, "translate-ready", settled);
        for width in [840., 420., 320.] {
            v.size(width, 446.);
            v.draw(&mut c, settled);
            for act in (0..5).map(Act::Lang).chain([Act::Translate]) {
                let b = v.hits.iter().find(|h| h.a == act).unwrap().b;
                let (x, y) = b.mid();
                assert!(b.x >= 0. && b.w >= 30. && b.x + b.w <= width);
                assert_eq!(v.hit(x, y), act);
            }
        }
        v.size(840., 446.);
        v.translation.clear();
        v.page = Page::Environments;
        frame(&mut v, &mut c, "environments", settled);
        v.page = Page::Editing;
        v.env_apps = ["显示设置", "蓝牙", "Wi-Fi"]
            .into_iter()
            .enumerate()
            .map(|(i, name)| {
                (
                    Placement {
                        name: name.into(),
                        index: i,
                        display: "DISPLAY1".into(),
                        state: if i == 0 { 3 } else { 1 },
                        x: if i == 2 { 900 } else { 0 },
                        width: [1600, 900, 700][i],
                        height: 860,
                        work_width: 1600,
                        work_height: 860,
                        ..Default::default()
                    },
                    true,
                )
            })
            .collect();
        frame(&mut v, &mut c, "record", settled);
        // Cover the populated states as well as the empty shell.
        v.edit_name = "开发".into();
        v.env_apps = vec![
            (
                Placement {
                    name: "Microsoft Edge".into(),
                    display: r"\\.\DISPLAY2".into(),
                    browser: true,
                    expanded: true,
                    width: 960,
                    height: 1040,
                    work_width: 1920,
                    work_height: 1040,
                    pages: vec![
                        data::BrowserPage {
                            title: "项目看板".into(),
                            active: true,
                            address: "https://projects.example.org/board".into(),
                            ..Default::default()
                        },
                        data::BrowserPage {
                            index: 1,
                            title: "临时参考".into(),
                            address: "https://example.org/notes".into(),
                            omitted: true,
                            ..Default::default()
                        },
                    ],
                    ..Default::default()
                },
                true,
            ),
            (
                Placement {
                    name: "Visual Studio Code".into(),
                    display: "DISPLAY1".into(),
                    x: 960,
                    width: 960,
                    height: 1040,
                    work_width: 1920,
                    work_height: 1040,
                    ..Default::default()
                },
                true,
            ),
            (
                Placement {
                    name: "文件资源管理器".into(),
                    folder: r"C:\工作资料".into(),
                    state: 3,
                    ..Default::default()
                },
                true,
            ),
        ];
        frame(&mut v, &mut c, "env-web", settled);
        assert_eq!(v.hit(34., 89.), Act::EnvToggle(0));
        assert_eq!(v.hit(79., 89.), Act::EnvToggle(0));
        assert_eq!(v.env_apps[0].0.display_label(), "显示器 2");
        assert_eq!(v.hit(130., 89.), Act::Expand(0));
        assert_eq!(v.hit(781., 28.), Act::EnvSave);
        v.env_apps[0].1 = false;
        v.draw(&mut c, settled);
        assert_eq!(v.hit(130., 89.), Act::EnvToggle(0));
        assert!(!v
            .hits
            .iter()
            .any(|z| matches!(z.a, Act::Extra(0) | Act::Tab(0, _))));
        v.env_apps[0].1 = true;
        v.env_apps[0].0.extra = Some(String::new());
        v.url_index = Some(0);
        frame(&mut v, &mut c, "env-url", settled);
        let single = v.url_boxes[&0];
        assert_eq!(v.hit(single.x + 3., single.mid().1), Act::Extra(0));
        v.env_apps[0].0.extra = Some(
            "https://one.test/\r\nhttps://two.test/\r\nhttps://three.test/\r\nhttps://four.test/"
                .into(),
        );
        v.draw(&mut c, settled);
        assert!((v.url_boxes[&0].h - single.h - 36.).abs() < 0.1);
        v.url_index = None;
        v.env_apps[0].0.expanded = false;
        v.env_apps[0].0.extra = None;
        for i in 0..5 {
            v.env_apps.insert(
                0,
                (
                    Placement {
                        name: format!("其他窗口 {i}"),
                        ..Default::default()
                    },
                    true,
                ),
            );
        }
        v.draw(&mut c, settled);
        assert_eq!(v.scroll, 0.);
        v.expand_browser(5);
        assert!(v.scroll > 0.);
        frame(&mut v, &mut c, "env-lower-browser", settled);
        assert!(v
            .hits
            .iter()
            .any(|hit| hit.a == Act::Tab(5, 1) && hit.b.h >= 48.));
        v.scroll = 0.;
        v.page = Page::Environments;
        v.environments = vec![Environment {
            id: "env:abc".into(),
            name: "开发".into(),
            count: 3,
            pages: 1,
        }];
        v.notice("工作环境已保存");
        v.until = Some(settled + Duration::from_secs(1));
        frame(&mut v, &mut c, "env-saved", settled);
        assert_eq!(v.hit(749., 99.), Act::EnvEdit(0));
        assert_eq!(v.hit(785., 99.), Act::EnvMore(0));
        v.confirm = Some(0);
        v.until = None;
        frame(&mut v, &mut c, "env-confirm", settled);
        assert!(!v.hits.iter().any(|h| matches!(h.a, Act::EnvRun(_))));
        v.confirm = None;
        v.environments = (0..18)
            .map(|n| Environment {
                id: format!("env:{n}"),
                name: format!("研发工作区 {n}"),
                count: 4,
                pages: 2,
            })
            .collect();
        v.draw(&mut c, settled);
        let track = v.bar.track.unwrap();
        let (x, y) = track.thumb.mid();
        assert_eq!(v.hit(x, y), Act::None);
        assert!(v.grab_bar(x, y));
        v.move_bar(track.area.y + track.area.h + 120.);
        v.bar.release();
        frame(&mut v, &mut c, "env-scroll", settled);
        assert!((v.scroll - v.max_scroll).abs() < 0.01 && v.scroll > 0.);
        assert!(v.hits.iter().any(|h| h.a == Act::EnvRun(17)));
        let last_offset = v.scroll;
        v.loading = true;
        v.draw(&mut c, settled);
        assert_eq!(v.scroll, last_offset);
        assert!(v.bar.track.is_some());
        assert!(!v
            .hits
            .iter()
            .any(|h| matches!(h.a, Act::EnvEdit(_) | Act::EnvRun(_) | Act::EnvMore(_))));
        v.loading = false;
        v.reset();
        v.model
            .catalog(json!({"hidden":["system:bluetooth","app:removed","system:colors"]}));
        v.hidden = true;
        v.hidden_since = Some(t);
        assert!(v.animating(t + Duration::from_millis(65)));
        frame(&mut v, &mut c, "hidden", settled);
        let removed = v.model.map["app:removed"];
        assert!(matches!(v.model.items[removed].source, Source::Unavailable));
        assert!(v.hits.iter().any(|h| h.a == Act::Unhide(removed)));
        let hidden = (0..150).map(|i| format!("app:{i}")).collect::<Vec<_>>();
        v.model.catalog(json!({"hidden":hidden}));
        v.hidden_scroll = 39.;
        v.draw(&mut c, settled);
        let restores = v
            .hits
            .iter()
            .filter(|h| matches!(h.a, Act::Unhide(_)))
            .collect::<Vec<_>>();
        assert!(!restores.is_empty() && restores.len() < 12);
        assert!(restores
            .iter()
            .all(|h| h.b.y >= 88. && h.b.y + h.b.h < 407.));
        v.model.catalog(json!({"hidden":[]}));
        frame(&mut v, &mut c, "hidden-empty", settled);
        assert!(!v
            .hits
            .iter()
            .any(|h| matches!(h.a, Act::Unhide(_) | Act::RevealAll)));
        assert!(v
            .model
            .items
            .iter()
            .all(|e| e.source != Source::Unavailable));
    }
    unsafe {
        CoUninitialize();
    }
}
