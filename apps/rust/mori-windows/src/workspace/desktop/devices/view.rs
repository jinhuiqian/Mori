//! Device identity, pairing and the shared file/album workspace.
use super::*;
use files::Button as Tab;
fn welcome(ui: &mut Ui, b: R, active: bool) {
    let p = ui.p;
    let border = if p.dark { 0x8998b2 } else { 0x4b6080 };
    let light = if p.dark { 0x172337 } else { 0xf8fbff };
    let glass = if p.dark { 0x2d415d } else { 0xdae8ff };
    let (mid, cy) = b.mid();
    let font = ui.c.text_scale();
    let short = b.h < 292.;
    let title_h = (27. * font).round() + 2.;
    let line_h = (23. * font).round();
    let instruction = "手机点「连接电脑」，按名称选择这台电脑。";
    let wrap = ui.c.measure(instruction, 14., 400) > b.w - 14.;
    let lines = if wrap { 3. } else { 2. };
    let btn_w = (56. * font + 32.).max(124.).min(b.w - 8.);
    let btn_h = (20. * font + 12.).round().max(40.);
    let body_h = title_h + line_h * lines + 11. + btn_h;
    let spacing = if short || b.h < body_h + 146. {
        6.
    } else {
        20.
    };
    // Preserve the gap beneath the only action. With large Windows text
    // and a wrapped navigation bar, shrink the illustration first.
    let room = b.h - body_h - 2. * spacing - 24.;
    let scale = if room < 36. {
        0.
    } else {
        (room / 106.).min(1.)
    };
    let y = (cy - (106. * scale + spacing * 2. + body_h) * 0.5).max(b.y);
    let x = mid - 95. * scale;
    if scale > 0. {
        let rect = |left: f32, top: f32, w: f32, h: f32, radius: f32, color| {
            ui.c.round(
                r(x + left * scale, y + top * scale, w * scale, h * scale),
                radius * scale,
                color,
            )
        };
        rect(59., 78., 14., 15., 2., border);
        rect(42., 91., 48., 4., 2., border);
        rect(2., 3., 128., 80., 10., border);
        rect(5., 6., 122., 74., 7., light);
        rect(9., 10., 114., 66., 5., glass);
        rect(145., 26., 42., 77., 10., border);
        rect(148., 29., 36., 71., 7., light);
        rect(151., 32., 30., 65., 5., glass);
        rect(160., 30., 12., 3., 1.5, border);
        rect(159., 95., 14., 2., 1., border);
        rect(155., 47., 22., 21., 5., 0x2b65eb);
        rect(159., 53., 14., 2.4, 1.2, 0xffffff);
        rect(159., 59., 9., 2.4, 1.2, 0xffffff);
        for dx in [101., 113., 125., 137.] {
            rect(dx - 5., 49., 10., 10., 5., light);
            rect(
                dx - 3.1,
                50.9,
                6.2,
                6.2,
                3.1,
                if p.dark { 0x60e2bc } else { 0x119f81 },
            )
        }
        ui.c.icon("brand", x + 66. * scale, y + 42. * scale, 36. * scale, None);
    }
    let y = y + 106. * scale + spacing;
    let full = body_h + 2. * spacing + 20. <= b.h;
    let steps = if full {
        lines
    } else if b.h >= line_h * 2. + btn_h + 34. {
        2.
    } else {
        1.
    };
    let y = if full {
        y
    } else {
        (cy - (line_h * steps + 12. + btn_h) * 0.5).max(b.y)
    };
    let bottom = if full {
        y + title_h + 10. + line_h * lines + spacing
    } else {
        (y + line_h * steps + 12.)
            .min(b.y + b.h - btn_h - 10.)
            .max(b.y)
    };
    if full {
        let title = "和 Android 手机互传文件、同步待办";
        let title = if ui.c.measure(title, 21., 600) <= b.w - 12. {
            title
        } else {
            "连接 Android 手机"
        };
        ui.c.center(
            r(b.x, y, b.w, title_h),
            title,
            if short { 18. } else { 21. },
            600,
            p.ink,
        );
        ui.c.center(
            r(b.x, y + title_h + 7., b.w, line_h),
            "手机和电脑连上同一网络。",
            14.,
            400,
            p.muted,
        );
        if wrap {
            for (i, part) in ["手机点「连接电脑」，", "按名称选择这台电脑。"]
                .into_iter()
                .enumerate()
            {
                ui.c.center(
                    r(b.x, y + title_h + 7. + line_h * (i + 1) as f32, b.w, line_h),
                    part,
                    14.,
                    400,
                    p.muted,
                )
            }
        } else {
            ui.c.center(
                r(b.x, y + title_h + 7. + line_h, b.w, line_h),
                instruction,
                14.,
                400,
                p.muted,
            );
        }
    } else if bottom - y >= line_h {
        ui.c.center(
            r(b.x, y, b.w, line_h),
            "手机和电脑连上同一网络。",
            14.,
            400,
            p.muted,
        );
        if steps == 2. {
            ui.c.center(
                r(b.x, y + line_h, b.w, line_h),
                "手机端点「连接电脑」",
                14.,
                400,
                p.muted,
            );
        }
    }
    ui.primary(
        r(mid - btn_w * 0.5, bottom, btn_w, btn_h),
        Action::Connect,
        "连接手机",
        "",
        active,
    );
}
impl App {
    fn identity(&self, ui: &mut Ui, b: R) {
        let p = ui.p;
        let online = self.peer.as_ref().is_some_and(|peer| peer.connected());
        let local = self.book.current.is_empty() && !self.paired && !online;
        let first = local && self.book.count() == 0 && !self.book.home_paired;
        let (x, cy) = (b.x + 6., b.mid().1);
        let manage = !first;
        let name = if local && !first {
            "选择手机"
        } else if self.book.current.is_empty() && !local {
            "我的手机"
        } else {
            self.book.label()
        };
        let status = if first {
            "尚未配对"
        } else if local {
            "本机文件"
        } else {
            self.link_status()
        };
        let phone = self
            .peer
            .as_ref()
            .filter(|_| online && !local)
            .map(|s| s.phone())
            .unwrap_or_default();
        // Keep the two status rows legible on short windows. The model
        // string is never parsed as battery data.
        let factor = ui.c.text_scale();
        let name_h = (20. * factor).round();
        let row_h = (18. * factor).round();
        let battery = phone.battery.filter(|_| b.h >= name_h + row_h * 2. + 6.);
        let icon = if b.h >= 70. { 42. } else { 30. };
        let success = if p.dark { 0x22c55e } else { 0x1b743d };
        if manage && !self.switching {
            ui.hit(Action::ManageDevices, b, 9.)
        }
        ui.c.icon(
            if local {
                "system:display"
            } else {
                "command:mirror"
            },
            x + icon / 2.,
            cy,
            icon,
            None,
        );
        let text = x + icon + 10.;
        let width = (b.x + b.w - text - 8.).max(17.);
        let top =
            cy - (name_h + row_h + 3. + if battery.is_some() { row_h + 3. } else { 0. }) * 0.5;
        let actual = (ui.c.measure(name, 15.5, 600).ceil() + 0.5).min((width - 19.).max(18.));
        ui.c.text(r(text, top, actual, name_h), name, 15.5, 600, p.ink);
        if manage {
            ui.c.material(
                "keyboard_arrow_down_rounded",
                text + actual + 10.5,
                top + name_h * 0.5,
                16.,
                p.muted,
            );
        }
        ui.c.round(
            r(text, top + name_h + row_h * 0.5, 6., 6.),
            3.,
            if online {
                success
            } else {
                crate::graphics::blend(p.paper, p.muted, 0.55)
            },
        );
        ui.c.text(
            r(text + 12., top + name_h + 3., width - 12., row_h),
            status,
            13.,
            400,
            p.supporting(),
        );
        if let Some(percent) = battery {
            let (icon, tint, info) = if phone.charging {
                ("bolt_rounded", success, format!("{percent}% · 充电中"))
            } else {
                ("battery_std_rounded", p.muted, format!("{percent}% 电量"))
            };
            let base = top + name_h + row_h + 6.;
            ui.c.material(icon, text + 6.5, base + row_h * 0.5, 13., tint);
            ui.c.text(
                r(text + 15., base, (width - 15.).max(1.), row_h),
                &info,
                13.,
                400,
                p.muted,
            );
        }
    }
    fn connection_action(&self) -> &'static str {
        if self.peer.is_some() {
            "查看连接"
        } else if !self.paired {
            "连接手机"
        } else if !self.link_allowed {
            "恢复同步"
        } else if self.sync_session.failed {
            "重试"
        } else {
            "正在重连"
        }
    }
    fn connect_view(&self, ui: &mut Ui, b: R) {
        let p = ui.p;
        let peer = self.peer.as_ref();
        let stopped = peer.is_none() || peer.is_some_and(|v| v.failed());
        let (mid, cy) = b.mid();
        let (title, label) = if stopped {
            if !self.paired {
                ("连接手机", "手机和电脑连上同一网络。")
            } else if !self.link_allowed {
                ("同步已暂停", "恢复后会自动连接已配对的手机。")
            } else if self.sync_session.failed {
                ("连接异常", "请检查电脑的网络连接后重试。")
            } else {
                ("正在重连", "保持两端在同一局域网。")
            }
        } else if peer.is_some_and(|p| p.address().is_none()) {
            ("等待局域网", "网络恢复后会自动重连。")
        } else if peer.is_some_and(|v| v.waiting()) {
            ("等待手机确认", "请在手机上核对配对信息。")
        } else {
            ("连接设备", "在手机端 Mori 点「连接电脑」，或扫描二维码。")
        };
        let top = cy - ((b.h - 120.).clamp(20., 250.) + 115.) * 0.5;
        ui.c.center(r(b.x, top, b.w, 28.), title, 19., 600, p.ink);
        ui.c.center(r(b.x, top + 31., b.w, 22.), label, 13., 400, p.muted);
        let space = (b.h - 128.).clamp(48., 250.);
        if let Some(server) = peer.filter(|p| !stopped && p.address() == Some(p.addr)) {
            let q = &server.qr;
            let size = (space / q.0 as f32).floor().max(1.) * q.0 as f32;
            if let Some(bitmap) = ui.c.bitmap(q.0, q.1, &q.2) {
                let dest = r((mid - size / 2.).round(), (top + 57.).round(), size, size);
                unsafe {
                    ui.c.target.DrawBitmap(&bitmap,Some(&dest.d2d()),1.,windows::Win32::Graphics::Direct2D::D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,None)
                }
            }
            if b.h >= 310. {
                ui.c.center(
                    r(b.x, top + 59. + size, b.w, 20.),
                    &server.addr.to_string(),
                    12.5,
                    400,
                    p.muted,
                )
            }
        } else {
            ui.c.icon(
                "command:mirror",
                mid,
                top + 54. + space * 0.5,
                space.min(90.),
                None,
            )
        }
        let y = (top + space + 82.).min(b.y + b.h - 37.);
        if stopped {
            ui.primary(
                r(mid - 58., y, 116., 36.),
                Action::Connect,
                self.connection_action(),
                "",
                self.loaded && !self.busy && self.sync_session.pending == 0,
            )
        } else {
            ui.button(
                r(mid - 58., y, 116., 36.),
                Action::Disconnect,
                "暂停同步",
                false,
            )
        }
    }

    pub(in super::super) fn devices(&mut self, ui: &mut Ui, area: R) {
        let p = ui.p;
        if self.switching {
            ui.c.center(area, "正在切换设备…", 14., 500, p.muted);
            return;
        }
        let online = self.peer.as_ref().is_some_and(|s| s.connected());
        if self.file_view.album && !online {
            self.close_gallery();
            self.file_view.files = true;
        }
        if !self.file_view.files && !self.file_view.album && online {
            self.file_view.files = true
        }
        if !self.file_view.files
            && !self.file_view.album
            && !self.paired
            && self.book.count() == 0
            && self.peer.is_none()
        {
            // The transfer journal can become available after the initial
            // profile reply. Do not hide existing local copies on this page.
            if self.transfers.as_ref().is_some_and(|hub| hub.has_jobs()) {
                self.file_view.files = true;
            } else {
                welcome(ui, area, !self.busy && self.loaded);
                return;
            }
        }
        let (rail, mut b) = ui.sheet(area, 540.);
        let album = self.file_view.album;
        let files = self.file_view.files;
        let sent = self.file_view.sent();
        let album_action = Action::Files(Tab::Album(link::gallery::Pick::Show));
        if let Some(pane) = rail {
            let pad = (56. * ui.c.text_scale() + 8. - 74.).max(0.);
            self.identity(ui, r(pane.x, pane.y, pane.w, 74. + pad));
            let pane = pane.offset(0., pad);
            ui.separator(r(pane.x + 2., pane.y + 87., pane.w - 4., 1.));
            for (i, (name, key, action, active)) in [
                (
                    "收到的文件",
                    "feature:inbox",
                    Action::Files(Tab::Scope(1)),
                    files && !sent,
                ),
                (
                    "发送记录",
                    "command:send",
                    Action::Files(Tab::Scope(2)),
                    files && sent,
                ),
                ("手机相册", "feature:library", album_action, album),
            ]
            .iter()
            .enumerate()
            {
                if *action == album_action && !online {
                    continue;
                }
                ui.choice(
                    r(pane.x, pane.y + 102. + i as f32 * 43., pane.w, 40.),
                    *action,
                    name,
                    key,
                    *active,
                );
            }
            if let Some(peer) = self.peer.as_ref().filter(|_| online) {
                ui.separator(r(pane.x + 2., pane.y + 243., pane.w - 4., 1.));
                let cast = r(pane.x, pane.y + 259., pane.w, 36.);
                let label = peer.mirror_label();
                let stop = label == "结束投屏";
                let inviting = label == "取消邀请";
                let (fill, border, ink) = if stop {
                    (p.danger, p.danger, p.danger)
                } else if inviting {
                    (p.selected, p.accent, p.action)
                } else {
                    (p.soft, p.line, p.ink)
                };
                let alpha = if stop {
                    0.08
                } else if inviting {
                    0.72
                } else if p.dark {
                    0.45
                } else {
                    0.68
                };
                let edge = if stop {
                    0.28
                } else if inviting {
                    0.24
                } else if p.dark {
                    0.45
                } else {
                    0.65
                };
                ui.c.round_a(cast, 8., fill, alpha);
                ui.c.rim(
                    cast,
                    8.,
                    crate::graphics::blend(p.paper, border, edge),
                    0.75,
                );
                let enabled = !self.busy && self.loaded && label != "投屏不可用";
                if enabled {
                    ui.hit(Action::Cast, cast, 8.);
                }
                if stop {
                    ui.c.material(
                        "stop_circle_outlined",
                        cast.x + 19.5,
                        cast.mid().1,
                        17.,
                        ink,
                    );
                } else {
                    ui.c.colored_icon(
                        "command:mirror",
                        cast.x + 20.,
                        cast.mid().1,
                        18.,
                        false,
                        if enabled { 1. } else { 0.38 },
                    );
                }
                ui.c.text(
                    r(cast.x + 37., cast.y, cast.w - 48., cast.h),
                    label,
                    13.5,
                    500,
                    ink,
                );
            } else if files && self.peer.is_some() {
                ui.choice(
                    r(pane.x, pane.y + 216., pane.w, 36.),
                    Action::Files(Tab::Page(false)),
                    self.connection_action(),
                    "command:mirror",
                    false,
                );
            }
        } else {
            let scale = ui.c.text_scale();
            let h = if b.h < 305. {
                47f32.max(38. * scale + 5.)
            } else {
                68f32.max(56. * scale + 8.)
            };
            let reserve = if online {
                if b.w >= 434. && scale <= 1.1 {
                    260.
                } else {
                    140.
                }
            } else if !files || self.peer.is_some() {
                112.
            } else {
                8.
            };
            let w = (b.w - reserve).clamp(114., 320.);
            self.identity(ui, r(b.x - 4., b.y - 6., w, h));
            let mut x = b.x + w + 5.;
            let y = b.y + h / 2. - 22.;
            let small = online && b.x + b.w - x < 254. || !online && b.x + b.w - x < 104.;
            for (name, key, action, active) in [
                (
                    "传输",
                    "command:send",
                    Action::Files(Tab::Scope(if sent { 2 } else { 1 })),
                    files,
                ),
                ("相册", "feature:library", album_action, album),
                (
                    self.peer
                        .as_ref()
                        .filter(|_| online)
                        .map_or(self.connection_action(), |s| s.mirror_label()),
                    "command:mirror",
                    if online {
                        Action::Cast
                    } else if self.peer.is_some() {
                        Action::Files(Tab::Page(false))
                    } else {
                        Action::Connect
                    },
                    false,
                ),
            ] {
                if !online {
                    let keep = match action {
                        Action::Files(Tab::Scope(_)) => !files,
                        Action::Files(Tab::Page(false)) => files,
                        _ => false,
                    };
                    if !keep {
                        continue;
                    }
                }
                let width = if small {
                    40.
                } else if name.chars().count() < 3 {
                    69.
                } else {
                    100.
                };
                if small {
                    let pill = r(x, y, width, 34.);
                    if active {
                        ui.c.round(pill, 8., p.selected)
                    }
                    ui.hit(action, pill, 8.);
                    ui.c.icon(key, pill.mid().0, pill.mid().1, 19., None);
                } else {
                    ui.choice(r(x, y, width, 34.), action, name, key, active)
                }
                x += 4. + width;
            }
            b.y += h + 3.;
            b.h -= h + 3.;
        }
        if album {
            if let Some(mut gallery) = self.peer.as_ref().and_then(|s| s.gallery()) {
                gallery.draw(
                    ui,
                    b,
                    &mut self.file_view.scroll,
                    &mut self.file_view.artwork,
                    rail.is_some(),
                )
            }
        } else if files {
            self.draw_files(ui, b, rail.is_some());
        } else {
            self.connect_view(ui, b)
        }
    }
}
