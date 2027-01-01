//! The launcher is fixed-size. Lay out the editor and native text fields
//! together, so wrapping a URL never displaces its own hit area.
use super::*;

fn tab_height(scale: f32, titled: bool) -> f32 {
    if titled {
        (34. * scale).round() + 16.
    } else {
        (18. * scale + 12.).max(38.)
    }
}
impl View {
    // If a browser is near the lower edge, reveal its first two pages
    // without moving a row that already has enough room below it.
    pub(crate) fn expand_browser(&mut self, index: usize) {
        let Some((pos, true)) = self.env_apps.get_mut(index) else {
            return;
        };
        if !pos.browser {
            return;
        }
        pos.expanded = !pos.expanded;
        if !pos.expanded {
            return;
        }
        let Some(row) = self
            .hits
            .iter()
            .find(|h| h.a == Act::Expand(index))
            .map(|h| h.b)
        else {
            return;
        };
        let scale = self.text_scale;
        let preview = pos
            .pages
            .iter()
            .take(2)
            .map(|tab| tab_height(scale, !tab.title.is_empty()))
            .sum::<f32>()
            + if pos.pages.len() <= 2 {
                (18. * scale + 14.).max(40.)
            } else {
                0.
            };
        let bottom = self.h - (16. * scale).round() - 22.;
        let shift = (row.y + row.h + preview - bottom)
            .max(0.)
            .min((row.y - 62.).max(0.));
        self.scroll += shift;
    }
    fn env_top(&self) -> (R, R, R) {
        let s = self.text_scale;
        let save_w = 68f32.max(30. * s + 26.);
        let save_h = 28f32.max(20. * s + 6.).min(49.);
        let info = (107. * s).min((self.w - 216. - save_w).max(0.));
        let save = r(self.w - save_w - 16., (55. - save_h) * 0.5, save_w, save_h);
        let h = 35f32.max(22. * s + 6.).min(51.);
        (
            r(48., (55. - h) * 0.5, (save.x - info - 48.).max(44.), h),
            r(save.x - info, 0., info, 55.),
            save,
        )
    }
    pub(super) fn environment_name_box(&self) -> R {
        let (b, _, _) = self.env_top();
        r(b.x + 15., b.y + 2., (b.w - 30.).max(1.), b.h - 4.)
    }
    fn env_button(&mut self, c: &mut Canvas, b: R, action: Act, title: &str, enabled: bool) {
        let p = self.palette;
        let fg = if enabled {
            0xffffff
        } else {
            blend(p.bg, p.ink, 0.38)
        };
        let color = if !enabled {
            p.soft
        } else if self.hovered == action {
            blend(p.accent, 0, 0.08)
        } else {
            p.accent
        };
        c.round(b, 10., color);
        let face = (14. * self.text_scale).min(b.h - 6.);
        if action == Act::Record {
            let label = c.measure(title, face, 600);
            let x = b.mid().0 - (label + 25.) * 0.5;
            c.material("add_rounded", x + 8.5, b.mid().1, 17., fg);
            c.text(r(x + 25., b.y, label + 1., b.h), title, face, 600, fg);
        } else {
            c.center(b, title, face, 600, fg);
        }
        if enabled {
            let h = b.h.max(36.);
            self.zone(r(b.x, b.mid().1 - h * 0.5, b.w, h), action, "");
        }
    }
    pub(super) fn environment_editor(&mut self, c: &mut Canvas) {
        let p = self.palette;
        let s = self.text_scale;
        let w = self.w;
        let (field, info, save) = self.env_top();
        let count = self.env_apps.iter().filter(|(_, checked)| *checked).count();
        // Padding and outline are part of the same name input target.
        if !self.loading {
            self.zone(field, Act::Focus, "");
        }
        c.rim(
            field,
            10.,
            if self.url_index.is_none() {
                blend(p.line, p.accent, 0.42)
            } else {
                p.line
            },
            1.,
        );
        c.center(info, &format!("已选 {count} 个窗口"), 13. * s, 400, p.sub);
        self.env_button(
            c,
            save,
            Act::EnvSave,
            "保存",
            !self.loading && count > 0 && !self.edit_name.trim().is_empty(),
        );
        let web = self
            .env_apps
            .iter()
            .any(|(pos, chosen)| *chosen && pos.browser);
        let footer = if web { (16. * s).round() + 14. } else { 8. };
        let bottom = self.h - footer;
        let mut y = 62. - self.scroll;
        let row_h = (40. * s).round() + 14.;
        let mut targets = Vec::new();
        c.clip(r(0., 56., w, (bottom - 56.).max(1.)));
        for (k, (pos, checked)) in self.env_apps.iter().enumerate() {
            let yes = *checked;
            let tint = if yes { p.accent } else { p.muted };
            if y + row_h >= 56. && y < bottom {
                let cy = y + row_h * 0.5;
                let row = r(14., y, w - 28., row_h);
                if matches!(self.hovered,Act::EnvToggle(i)|Act::Expand(i) if i==k) {
                    c.round_a(row, 9., p.ink, 0.05);
                }
                environment_check(c, 34., cy, yes, true, p);
                let screen = r(54., cy - 16.5, 50., 33.);
                c.round(screen, 5., p.soft);
                c.rim(screen, 5., p.line, 1.);
                let (x0, y0, ww, hh) = pos.fractions();
                let view = r(
                    screen.x + 3. + 44. * x0,
                    screen.y + 3. + 27. * y0,
                    ww * 44.,
                    hh * 27.,
                );
                c.round_a(view, 2., tint, 0.22);
                c.rim(view, 2., tint, 1.);
                let screen_name = pos.display_label();
                let edge = (w - 54.).max(120.);
                let quick = pos
                    .tab_choice()
                    .filter(|_| yes && !self.loading && edge - 118. > 183. * s);
                let quick_w = if quick.is_some() {
                    (68. * s + 24.).round()
                } else {
                    0.
                };
                let right = edge - quick_w;
                let info_w = c.measure(&screen_name, 12.5 * s, 400).ceil() + 3.;
                let details = !screen_name.is_empty() && right - 118. - info_w > 118. * s;
                if details {
                    c.text(
                        r(right - info_w, cy - 10. * s, info_w, 20. * s),
                        &screen_name,
                        12.5 * s,
                        400,
                        if yes { p.sub } else { p.muted },
                    );
                }
                let width = (right - 118. - if details { info_w + 16. } else { 0. }).max(1.);
                let mut note = pos.content_label();
                if !pos.folder.is_empty() && c.measure(&note, 13. * s, 400) > width {
                    note = short_path(c, &pos.folder, "", None, width, 13. * s);
                }
                if !details && note.is_empty() {
                    note = screen_name;
                }
                let title_y = if note.is_empty() {
                    cy - 10. * s
                } else {
                    cy - 20. * s
                };
                c.text(
                    r(118., title_y, width, 20. * s),
                    &pos.name,
                    15. * s,
                    600,
                    if yes { p.ink } else { p.muted },
                );
                if !note.is_empty() {
                    c.text(
                        r(118., cy + 2. * s, width, 18. * s),
                        &note,
                        13. * s,
                        400,
                        if yes { p.sub } else { p.muted },
                    );
                }
                targets.push((row, Act::EnvToggle(k)));
                if yes && pos.browser {
                    let enter = !pos.expanded
                        && pos.pages.is_empty()
                        && pos.extra.as_deref().is_none_or(|s| s.trim().is_empty());
                    targets.push((
                        r(108., y, w - 122., row_h),
                        if enter { Act::Extra(k) } else { Act::Expand(k) },
                    ));
                    c.material(
                        if enter {
                            "add_rounded"
                        } else if pos.expanded {
                            "expand_less_rounded"
                        } else {
                            "expand_more_rounded"
                        },
                        w - 36.,
                        cy,
                        20.,
                        p.sub,
                    );
                    if let Some(all) = quick {
                        let label = if all {
                            "全选网页"
                        } else {
                            "只留当前页"
                        };
                        let action = Act::PickTabs(k, all);
                        let area = r(right, cy - 18. * s, quick_w, 36. * s);
                        if self.hovered == action {
                            c.round_a(area.inset(2.), 9., p.accent, 0.08);
                        }
                        c.center(area, label, 13. * s, 500, p.blue);
                        targets.push((area, action));
                    }
                }
            }
            y += row_h;
            if !yes || !pos.browser || !pos.expanded {
                continue;
            }
            // Keep the browser hierarchy legible without a second nested panel.
            let branch_y = y;
            let start = pos.start_tab();
            for (j, tab) in pos.pages.iter().enumerate() {
                let h = tab_height(s, !tab.title.is_empty());
                if y + h > 56. && y < bottom {
                    let area = r(56., y, w - 74., h);
                    if self.hovered == Act::Tab(k, j) {
                        c.round_a(area, 8., p.ink, 0.05)
                    }
                    environment_check(c, 80., area.mid().1, !tab.omitted, true, p);
                    let ink = if tab.omitted { p.muted } else { p.ink };
                    let mark_current = !tab.omitted
                        && Some(tab.index) == start
                        && pos.pages.len() > 1
                        && w > 260. * s;
                    let badge = if tab.active { "当前页" } else { "起始页" };
                    let mut text_width = w - 172.;
                    if mark_current {
                        let label_w = c.measure(badge, 12. * s, 500).ceil() + 2.;
                        text_width -= label_w + 12.;
                        c.text(
                            r(w - label_w - 54., y, label_w, h),
                            badge,
                            12. * s,
                            500,
                            p.blue,
                        );
                    }
                    if tab.title.is_empty() {
                        c.text(
                            r(118., y, text_width.max(1.), h),
                            &tab.address,
                            13. * s,
                            500,
                            ink,
                        )
                    } else {
                        c.text(
                            r(118., y + 8., text_width.max(1.), 18. * s),
                            &tab.title,
                            13. * s,
                            500,
                            ink,
                        );
                        c.text(
                            r(118., y + 8. + 18. * s, text_width.max(1.), 16. * s),
                            &tab.address,
                            12. * s,
                            400,
                            if tab.omitted { p.muted } else { p.sub },
                        );
                    }
                    targets.push((area, Act::Tab(k, j)));
                }
                y += h;
            }
            if let Some(extra) = &pos.extra {
                let active = self.url_index == Some(k);
                let text_w = (w - 114.).max(1.);
                let lines = if extra.is_empty() {
                    1
                } else {
                    c.wrapped_lines(extra, text_w, 13. * s, 400)
                        .unwrap_or(3)
                        .clamp(1, 3)
                };
                let line_h = (18. * s).ceil();
                let height = line_h * lines as f32 + 15.;
                let area = r(60., y, w - 82., height);
                let input = r(76., y + 7., text_w, height - 14.);
                self.url_boxes.insert(k, input);
                if y < bottom && y + height > 56. {
                    if active {
                        c.stroke_round(area, 10., p.accent, 1.6)
                    } else {
                        c.rim(area, 10., p.line, 1.)
                    }
                    if extra.is_empty() {
                        c.text(
                            r(input.x, input.y, input.w, line_h),
                            "每行一个 http 或 https 网址",
                            13. * s,
                            400,
                            p.muted,
                        );
                    } else {
                        c.label(input, extra, 13. * s, 400, p.ink, false, lines);
                    }
                    targets.push((area, Act::Extra(k)));
                }
                y += height + 4.;
            } else {
                let h = 36f32.max(18. * s + 12.);
                let area = r(56., y, (74. + 60. * s).min(w - 72.), h);
                targets.push((area, Act::Extra(k)));
                if self.hovered == Act::Extra(k) {
                    c.round_a(area, 8., p.accent, 0.08);
                }
                let fg = p.blue;
                c.material("add_rounded", 80., area.mid().1, 16., fg);
                c.text(r(118., y, area.w - 64., h), "补充网址", 13.5 * s, 500, fg);
                y += h + 4.;
            }
            let from = (branch_y + 4.).max(56.);
            let to = (y - 17.).min(bottom);
            if to > from {
                c.round(
                    r(33., from, 2., to - from),
                    1.,
                    blend(p.line, p.accent, 0.14),
                );
            }
        }
        c.pop();
        self.max_scroll = (y + self.scroll - bottom + 10.).max(0.);
        self.scroll_track(c, r(w - 6., 58., 3., bottom - 62.), false);
        for (mut b, a) in targets {
            let end = (b.y + b.h).min(bottom);
            b.y = b.y.max(56.);
            b.h = end - b.y;
            if b.h > 0. {
                self.zone(b, a, "");
            }
        }
        if web {
            c.text(
                r(20., bottom + 4., w - 40., footer - 11.),
                "网页地址仅加密保存在本机。",
                12. * s,
                400,
                p.sub,
            );
        }
    }
    pub(super) fn environment_list(&mut self, c: &mut Canvas) {
        let p = self.palette;
        let w = self.w;
        let s = self.text_scale;
        c.text(r(48., 0., w - 228., 55.), "工作环境", 16. * s, 600, p.ink);
        if self.environments.is_empty() {
            self.max_scroll = 0.;
            self.scroll = 0.;
        }
        if self.loading && self.environments.is_empty() {
            c.center(
                r(0., 70., w, self.h - 80.),
                "正在读取…",
                13. * s,
                400,
                p.muted,
            );
            return;
        }
        let button_w = (84. * s + 57.).min(w - 170.);
        let button_h = 28f32.max(20. * s + 6.).min(49.);
        if self.environments.is_empty() {
            let mid = self.h / 2. + 25.;
            c.entry(&environment_entry(0, "Mori"), w / 2., mid - 53. * s, 48., p);
            c.center(
                r(10., mid - 17. * s, w - 20., 30. * s),
                "把现在的桌面留给下次",
                18. * s,
                600,
                p.ink,
            );
            c.center(
                r(10., mid + 14. * s, w - 20., 21. * s),
                "选择应用、窗口布局和浏览器网页",
                13. * s,
                400,
                p.sub,
            );
            let top = (mid + 51. * s).min(self.h - button_h - 12.);
            self.env_button(
                c,
                r((w - button_w) / 2., top, button_w, button_h),
                Act::Record,
                "记录当前环境",
                true,
            );
            return;
        }
        self.env_button(
            c,
            r(
                w - button_w - 16.,
                (55. - button_h) * 0.5,
                button_w,
                button_h,
            ),
            Act::Record,
            "记录当前环境",
            !self.loading,
        );
        let step = 62f32.max(39. * s + 20.);
        self.max_scroll = (self.environments.len() as f32 * step - self.h + 80.).max(0.);
        c.clip(r(0., 56., w, self.h - 56.));
        self.scroll = self.scroll.min(self.max_scroll);
        let visible_from = ((self.scroll - 12.).max(0.) / step).floor() as usize;
        for k in visible_from..self.environments.len() {
            let item = &self.environments[k];
            let y = 68. + k as f32 * step - self.scroll;
            if y + step <= 56. {
                continue;
            }
            if y >= self.h {
                break;
            }
            let cy = y + step * 0.5;
            let tile = r(12., y, w - 24., step);
            if !self.loading && self.confirm.is_none() && self.hovered == Act::EnvRun(k) {
                c.round_a(tile, 10., p.ink, 0.045);
            }
            c.entry(&environment_entry(k, &item.name), 45., cy, 34., p);
            let confirming = self.confirm == Some(k);
            let label_w = (w - 212. - if confirming { 38. * s } else { 0. }).max(1.);
            c.text(
                r(74., cy - 19. * s, label_w, 20. * s),
                &item.name,
                15. * s,
                600,
                p.ink,
            );
            let detail = if confirming {
                "仅删除环境记录，保留已打开的窗口".to_owned()
            } else if item.pages > 0 {
                format!("{} 个窗口  ·  {} 个网页", item.count, item.pages)
            } else {
                format!("{} 个窗口", item.count)
            };
            c.text(
                r(74., cy + s, label_w, 18. * s),
                &detail,
                13. * s,
                400,
                p.sub,
            );
            if confirming {
                let unit = (30. * s + 20.).max(52.);
                for (index, label, act, color) in [
                    (0, "取消", Act::EnvCancel, p.blue),
                    (1, "删除", Act::EnvDelete(k), p.red),
                ] {
                    let b = r(w - 28. - unit * (2 - index) as f32, cy - 18., unit, 36.);
                    self.zone(b, act, "");
                    if self.hovered == act {
                        c.round_a(b, 9., color, 0.09);
                    }
                    c.center(b, label, 14. * s, 500, color);
                }
            } else {
                if !self.loading && self.confirm.is_none() {
                    self.zone(tile, Act::EnvRun(k), "");
                }
                let edit = r(w - 110., cy - 19., 38., 38.);
                let menu = r(w - 74., cy - 19., 38., 38.);
                for (rect, a, hint) in [
                    (edit, Act::EnvEdit(k), "编辑应用和网页"),
                    (menu, Act::EnvMore(k), "更多操作"),
                ] {
                    if self.loading || self.confirm.is_some() {
                        continue;
                    }
                    if self.hovered == a && self.menu.is_none() {
                        c.round_a(rect.inset(2.), 10., p.ink, 0.06);
                    }
                    self.zone(rect, a, hint);
                }
                c.material("tune_rounded", edit.mid().0, cy, 19., p.ink);
                for dy in [-6., 0., 6.] {
                    c.round(r(menu.mid().0 - 1.9, cy + dy - 1.9, 3.8, 3.8), 1.9, p.muted);
                }
            }
        }
        c.pop();
        self.scroll_track(c, r(w - 6., 58., 3., self.h - 62.), false);
    }
    pub(super) fn environment_receipt_moving(&self, now: Instant) -> bool {
        self.page == Page::Environments
            && self
                .until
                .is_some_and(|u| u.saturating_duration_since(now) > Duration::from_millis(2020))
    }
    pub(super) fn environment_receipt(&self, c: &mut Canvas, now: Instant) {
        let s = self.text_scale;
        let text = &self.status;
        let width = (c.measure(text, 13. * s, 600) + 66.).min(self.w - 24.);
        let height = (18. * s + 22.).max(42.);
        let elapsed = 2200.
            - self
                .until
                .unwrap_or(now)
                .saturating_duration_since(now)
                .as_secs_f32()
                * 1000.;
        let t = if self.reduce_motion {
            1.
        } else {
            bezier((elapsed / 180.).clamp(0., 1.), false)
        };
        let b = r(
            (self.w - width) / 2.,
            self.h - height - 24. + (1. - t) * 6.,
            width,
            height,
        );
        let (x, y) = (b.x + 26., b.mid().1);
        c.shadow(b, 13., 0x101827, 0.15, 18, 6.);
        c.round(b, 13., 0x161820);
        c.rim(b, 13., 0xffffff, 0.13);
        c.round_a(r(x - 11., y - 11., 22., 22.), 11., 0x30d9aa, 0.14);
        c.material("check_circle_rounded", x, y, 15., 0x44deb0);
        c.text(
            r(x + 21., b.y, width - 58., height),
            text,
            13. * s,
            600,
            0xffffff,
        );
    }
}
