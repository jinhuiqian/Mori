use super::{
    layout::{Fonts, Layout},
    model::*,
    paint::{Animation, Scene},
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
fn add(data: &mut Snapshot, tag: i32, id: i32, s: &str) {
    assert!(data.put(tag, id, &s.encode_utf16().collect::<Vec<_>>()));
}
#[test]
fn language_guidance_keeps_the_source_but_never_offers_an_identical_retry() {
    let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };
    {
        let mut f = Fonts::new().unwrap();
        for flags in [GUIDANCE, 0] {
            let mut data = Snapshot::new(7, flags, mode::TRANSLATE, 0);
            for (key, text) in [
                (field::TITLE, "日文"),
                (field::STATUS, "选择翻译服务"),
                (field::SOURCE, "確認してください"),
                (field::ERROR, "无法确定原文语言，可选择 Google 在线。"),
            ] {
                add(&mut data, key, 0, text);
            }
            let layout = Layout::build(&data, &View::default(), &mut f).unwrap();
            let has = |id| layout.buttons.iter().any(|v| v.0 == id);
            assert!(has(action::SERVICE) && has(action::ORIGINAL) && has(action::LANGUAGE + 1));
            assert_eq!(has(action::RETRY), flags == 0);
            assert!(!has(action::LANGUAGE));
            data.flags |= unavailable_target(2);
            let layout = Layout::build(&data, &View::default(), &mut f).unwrap();
            assert!(!layout.buttons.iter().any(|v| v.0 == action::LANGUAGE + 2));
            for n in [1, 3] {
                let (_, b) = layout
                    .buttons
                    .iter()
                    .find(|v| v.0 == action::LANGUAGE + n)
                    .unwrap();
                assert!(b.w > 36.);
                assert_eq!(layout.hit(b.mid_x(), b.mid_y()), action::LANGUAGE + n);
            }
        }
    }
    if initialized {
        unsafe { CoUninitialize() }
    }
}
#[test]
fn recovery_is_explicit_and_has_no_duplicate_provider_menu() {
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };
    {
        let mut f = Fonts::new().unwrap();
        for (alt, flags, source, reason) in [
            (1, GUIDANCE, "Спасибо", "本地无法识别原文语言。"),
            (0, 0, "An example", "网络中断，请重试。"),
        ] {
            let mut data = Snapshot::new(8, flags, mode::TRANSLATE, 0);
            add(&mut data, field::TITLE, 0, "原文");
            add(&mut data, field::SOURCE, 0, source);
            add(&mut data, field::ERROR, 0, reason);
            let key = action::PROVIDER + alt;
            add(
                &mut data,
                field::OPTION,
                key,
                if alt == 1 {
                    "Google 在线"
                } else {
                    "本地翻译"
                },
            );
            let view = View::default();
            let layout = Layout::build(&data, &view, &mut f).unwrap();
            let has = |a| layout.buttons.iter().any(|v| v.0 == a);
            assert!(has(key) && !has(action::SERVICE) && !has(action::ORIGINAL));
            assert_eq!(has(action::RETRY), flags == 0);
        }
    }
    if com {
        unsafe { CoUninitialize() }
    }
}

#[test]
fn package_controls_only_hit_live_actions() {
    let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };
    {
        let mut fonts = Fonts::new().unwrap();
        for (flags, enabled, disabled) in [
            (0, vec![action::SERVICE], vec![34, action::LICENSE]),
            (MENU, vec![34, action::LICENSE], vec![]),
            (
                MENU | DISABLED,
                vec![],
                vec![34, action::LICENSE, action::SERVICE],
            ),
        ] {
            let mut data = Snapshot::new(5, flags | CAN_COPY, mode::TRANSLATE, 0);
            add(&mut data, field::TITLE, 0, "英文");
            add(&mut data, field::STATUS, 0, "本地翻译");
            add(&mut data, field::SOURCE, 0, "Hello");
            add(&mut data, field::RESULT, 0, "你好");
            if data.has(MENU) {
                add(
                    &mut data,
                    field::MODEL,
                    action::MODEL,
                    "VoxNexus  ·  已安装",
                );
                add(&mut data, field::OPTION, action::MODEL, "确认移除");
                add(&mut data, field::OPTION, action::LICENSE, "许可");
            }
            let layout = Layout::build(&data, &View::default(), &mut fonts).unwrap();
            if flags == MENU {
                let scene = Scene::new(&layout, 1.5).unwrap();
                assert!(scene.render(
                    &layout,
                    &View::default(),
                    &Animation {
                        skeleton: 1.,
                        output: 1.,
                        eyes: 0
                    }
                ));
                scene.board.image.save_fixture("offline-menu");
            }
            for id in enabled {
                let rect = layout.buttons.iter().find(|v| v.0 == id).unwrap().1;
                assert!(
                    rect.x >= 0.
                        && rect.x + rect.w <= layout.width
                        && rect.y + rect.h <= layout.height
                );
                assert_eq!(layout.hit(rect.mid_x(), rect.mid_y()), id);
            }
            for id in disabled {
                assert!(!layout.buttons.iter().any(|v| v.0 == id));
            }
        }
    }
    if initialized {
        unsafe { CoUninitialize() }
    }
}
#[test]
fn visible_cases() {
    let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };

    {
        let mut fonts = Fonts::new().unwrap();
        for name in [
            "short",
            "providers",
            "term",
            "retry",
            "collapsed",
            "expanded",
            "bilingual",
        ] {
            let mut data = Snapshot::new(1, CAN_COPY, mode::TRANSLATE, 0);
            let mut view = View::default();
            let mut eyes = 3;
            match name {
                "short" | "providers" => {
                    add(&mut data, field::SOURCE, 0, "Keep your personal projects");
                    add(&mut data, field::RESULT, 0, "保留您的个人项目");
                    if name == "providers" {
                        data.flags |= MENU;
                        add(&mut data, field::OPTION, 31, "Google 在线");
                        add(&mut data, field::OPTION, 33, "离线模型");
                    }
                }
                "term" => {
                    add(&mut data, field::SOURCE, 0, "contract");
                    add(&mut data, field::RESULT, 0, "合同");
                    add(&mut data, field::PHONETIC, 0, "/ˈkɒntrækt/");
                    for (i, (form, text)) in [
                        ("n.", "合约；婚约；契约"),
                        ("vt.", "使皱缩；使缩短；感染；订约；缔结"),
                        ("vi.", "皱缩；收缩"),
                    ]
                    .iter()
                    .enumerate()
                    {
                        add(&mut data, field::POS, i as i32, form);
                        add(&mut data, field::DEFINITION, i as i32, text);
                    }
                }
                "retry" => {
                    data.flags = 0;
                    add(&mut data, field::OPTION, action::INSTALL, "下载并翻译");
                    add(&mut data, field::OPTION, action::LICENSE, "模型许可");
                    add(&mut data, field::OPTION, 31, "Google 在线");
                    eyes = 0;
                    add(&mut data, field::SOURCE, 0, "Schedule");
                    add(
                        &mut data,
                        field::ERROR,
                        0,
                        "首次翻译需下载 VoxNexus（363 MB）\n下载即表示同意模型许可。",
                    );
                }
                "collapsed" | "expanded" => {
                    view.expanded = name == "expanded";
                    add(
                        &mut data,
                        field::SOURCE,
                        0,
                        &["Please share the updated draft before Thursday's review."; 9].join("\n"),
                    );
                    add(
                        &mut data,
                        field::RESULT,
                        0,
                        "请在周四的评审前分享更新后的草稿。",
                    );
                }
                _ => {
                    data.flags |= HAS_PAIRS;
                    view.expanded = true;
                    let original = [
                        "Please send the file to team@example.com by next Monday.",
                        "Save changes.",
                        "Close the window.",
                    ];
                    let translated = [
                        "请最迟于下周一将文件发送至team@example.com。",
                        "保存更改。",
                        "关闭窗口。",
                    ];
                    add(&mut data, field::SOURCE, 0, &original.join("\n"));
                    add(&mut data, field::RESULT, 0, &translated.join("\n"));
                    let mut offset = 0;
                    for i in 0..3 {
                        add(&mut data, field::LEFT, offset, original[i]);
                        offset += original[i].encode_utf16().count() as i32 + 2;
                        add(&mut data, field::RIGHT, offset, translated[i]);
                        offset += translated[i].encode_utf16().count() as i32 + 2;
                    }
                }
            }
            add(
                &mut data,
                field::TITLE,
                0,
                if name == "retry" { "原文" } else { "英文" },
            );
            add(
                &mut data,
                field::STATUS,
                0,
                match name {
                    "retry" => "切换翻译服务",
                    "term" => "本地词典",
                    _ => "本地翻译",
                },
            );
            let layout = Layout::build(&data, &view, &mut fonts).unwrap();
            let mut scene = Scene::new(&layout, 2.0).unwrap();
            let frame = Animation {
                skeleton: 1.0,
                output: 1.0,
                eyes,
            };
            assert!(scene.render(&layout, &view, &frame));
            if name == "retry" {
                for id in [action::INSTALL, action::PROVIDER + 1, action::LICENSE] {
                    let rect = layout.buttons.iter().find(|b| b.0 == id).unwrap().1;
                    assert_eq!(layout.hit(rect.mid_x(), rect.mid_y()), id);
                    assert!(rect.x + rect.w <= layout.width);
                }
                assert!(!layout
                    .buttons
                    .iter()
                    .any(|b| matches!(b.0, action::RETRY | action::ORIGINAL | action::SERVICE)));
            }
            if matches!(name, "short" | "bilingual" | "retry" | "providers") {
                scene.board.image.save_fixture(&format!("selection-{name}"));
            }
            assert!(
                scene.board.image.pixels().iter().any(|p| (*p >> 24) > 0),
                "{name} is empty"
            );
            assert!(
                layout.width > 0.0 && layout.height > 0.0,
                "{name} has no hit area"
            );
            for (_, button) in &layout.buttons {
                assert!(
                    button.w > 0.0 && button.h > 0.0,
                    "{name} has a collapsed action"
                );
            }
        }
    }
    if initialized {
        unsafe {
            CoUninitialize();
        }
    }
}
