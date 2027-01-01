//! An overflow button opens a menu at the object. Blocking decisions keep
//! their title and explicit action, even when opened from a nested menu.
use super::*;

fn symbol(label: &str) -> &'static str {
    if label.starts_with('✓') {
        "check"
    } else if matches!(label, "移除记录" | "仅移除记录") {
        "material:history_rounded"
    } else if destructive(label) {
        "material:delete_outline_rounded"
    } else if label == "暂停同步" {
        "material:sync_disabled_rounded"
    } else if label == "查看连接" {
        "material:smartphone_rounded"
    } else if label == "记录设置" || label == "收起记录设置" {
        "material:tune_rounded"
    } else if label.contains("复制") {
        "copy"
    } else if label.starts_with("打开") {
        "material:arrow_outward_rounded"
    } else if label.contains("文件夹") || label.contains("分类") {
        "material:folder_open_rounded"
    } else if label.contains("路径") || label.contains("链接") {
        "open"
    } else if label.contains("预览") || label.starts_with("显示") || label == "查看全文" {
        "eye"
    } else if label.contains("编辑") || label.contains("重命名") || label.starts_with("修改")
    {
        "material:edit_outlined"
    } else if label.contains("置顶") || label.contains("固定") {
        "material:push_pin_outlined"
    } else if label.contains("标签") {
        "material:sell_outlined"
    } else if label.contains("附件") {
        "material:attach_file_rounded"
    } else if label.contains("提醒") || label.contains("日期") {
        "material:schedule_rounded"
    } else if label.contains("收纳盒") {
        "material:move_to_inbox_rounded"
    } else if label.contains("待办") {
        "material:checklist_rounded"
    } else if label.contains("发送") {
        "material:send_to_mobile_rounded"
    } else if label.contains("收藏") || label.contains("保留") {
        "material:bookmark_outline_rounded"
    } else if label.contains("相册") || label.contains("贴图") {
        "material:image_outlined"
    } else if label.contains("敏感") {
        "material:lock_outline_rounded"
    } else if label.starts_with("另存") || label.starts_with("保存") {
        "save"
    } else if label.starts_with("新建") || label.starts_with("添加") {
        "add"
    } else {
        ""
    }
}
fn destructive(label: &str) -> bool {
    [
        "删除",
        "清空",
        "解除配对",
        "永久",
        "移到回收站",
        "移入回收站",
        "移除",
    ]
    .iter()
    .any(|key| label.starts_with(key))
}
impl Panel {
    pub(in super::super) fn place_at(&mut self, b: R) {
        if self.text.is_none()
            && !self.confirm
            && self.connection.is_none()
            && self.fixed.is_none()
            && self.cast.is_none()
            && self.pairing.is_none()
            && !self.entries.is_empty()
        {
            self.anchor = Some(b)
        }
    }
    pub(super) fn popup(&mut self, ui: &mut Ui, b: R, anchor: R) {
        let p = ui.p;
        let icon = self
            .entries
            .iter()
            .any(|(name, _)| !symbol(name).is_empty());
        let leading = if icon { 39. } else { 13. };
        let width = self
            .entries
            .iter()
            .map(|(s, _)| ui.c.measure(s, 13.5, 400))
            .fold(0f32, f32::max);
        let attachment = self.task_attachment.is_some();
        let head = if attachment { 46. } else { 0. };
        let step = (18. * ui.c.text_scale() + 18.).round().max(36.);
        let min_width = if attachment {
            210.
        } else if self.entries.len() <= 3 {
            136.
        } else {
            162.
        };
        let width = if attachment {
            width.max(ui.c.measure(&self.title, 12.5, 600) - leading + 2.)
        } else {
            width
        };
        let width = (width + leading + 28.).clamp(min_width, (b.w - 26.).min(388.).max(min_width));
        let extent = self.entries.len() as f32 * step;
        let room_below = b.y + b.h - anchor.y - anchor.h - 12.;
        let room_above = anchor.y - b.y - 12.;
        let below = room_below >= extent + 16. + head || room_below >= room_above;
        let h = (extent + 16. + head)
            .min(room_above.max(room_below).max(132.))
            .min(b.h - 14.);
        let y = if below {
            anchor.y + anchor.h + 3.
        } else {
            anchor.y - 3. - h
        };
        let y = y.clamp(b.y + 7., (b.y + b.h - h - 7.).max(b.y + 7.));
        let x = if anchor.w > 70. || attachment && anchor.x + width + 8. <= b.x + b.w {
            anchor.x
        } else {
            anchor.x + anchor.w - width
        };
        let x = x.clamp(b.x + 7., (b.x + b.w - width - 7.).max(b.x + 7.));
        let rect = r(x, y, width, h);
        // Limit the compositing layer to the menu and its shadow. The
        // attachment point stays stationary even when opening upwards.
        let origin = (
            anchor.mid().0.clamp(rect.x, rect.x + rect.w),
            if below { rect.y } else { rect.y + rect.h },
        );
        let raised = ui.c.begin_popup(rect, self.opening, origin);
        ui.c.shadow(rect, 12., 0, if p.dark { 0.3 } else { 0.13 }, 10, 4.);
        ui.c.shadow(rect, 12., 0, 0.065, 3, 1.);
        ui.c.round(rect, 12., p.paper);
        ui.c.rim(rect, 12., p.line, 0.82);
        ui.inputs.areas.push((Action::PanelBody, rect));
        let mut list = rect.inset(8.);
        if attachment {
            ui.c.file_name(
                r(list.x + 8., list.y, list.w - 16., 20.),
                &self.title,
                12.5,
                600,
                p.ink,
            );
            ui.c.text(
                r(list.x + 8., list.y + 19., list.w - 16., 18.),
                ui.inputs.task_file_status,
                11.5,
                400,
                p.muted,
            );
            ui.separator(r(list.x + 4., list.y + head - 4., list.w - 8., 1.));
            list.y += head;
            list.h = (list.h - head).max(1.);
        }
        let max = (extent - list.h).max(0.);
        self.scroll = self.scroll.clamp(0., max);
        ui.inputs.max_scroll = max;
        ui.c.clip(list);
        for (i, (name, _)) in self.entries.iter().enumerate() {
            let y = list.y + i as f32 * step - self.scroll;
            let top = list.y.max(y);
            let end = (y + step - 1.).min(list.y + list.h);
            if top >= end {
                continue;
            }
            let danger = destructive(name);
            if danger && i > 0 && !destructive(&self.entries[i - 1].0) {
                ui.separator(r(list.x + 6., y - 1., list.w - 12., 1.))
            }
            let selected = name.starts_with('✓');
            let tint = if danger {
                p.danger
            } else if selected {
                p.action
            } else {
                p.ink
            };
            ui.hit(Action::Choice(i), r(list.x, top, list.w, end - top), 7.);
            let key = if attachment {
                match name.as_str() {
                    "另存为" => "material:save_alt",
                    _ => symbol(name),
                }
            } else {
                symbol(name)
            };
            if !key.is_empty() {
                ui.c.icon(
                    key,
                    list.x + 17.,
                    y + (step - 1.) * 0.5,
                    16.,
                    Some(if danger || selected { tint } else { p.muted }),
                )
            }
            let label = name.trim_start_matches('✓').trim_start();
            ui.c.text(
                r(list.x + leading, y, list.w - leading - 5., step - 1.),
                label,
                13.5,
                if selected { 600 } else { 400 },
                tint,
            )
        }
        if max > 0. {
            let track = (list.h * list.h / extent).max(15.);
            ui.c.round_a(
                r(
                    list.x + list.w - 2.,
                    list.y + (list.h - track) * self.scroll / max,
                    2.,
                    track,
                ),
                1.,
                p.muted,
                0.55,
            )
        }
        ui.c.pop();
        if raised {
            ui.c.end_popup()
        }
    }
    pub(super) fn confirmation(&mut self, ui: &mut Ui, b: R) {
        let p = ui.p;
        let label = &self.entries[0].0;
        let files = !self.review.is_empty();
        let secondary = self.entries.get(2).map(|s| s.0.as_str());
        let w = (b.w - 40.).min(if let Some(note) = self.description.as_deref() {
            (note
                .lines()
                .map(|line| ui.c.measure(line, 14., 400))
                .fold(0f32, f32::max)
                + 54.)
                .clamp(
                    if self.comparison.is_some() {
                        470.
                    } else if secondary.is_some() {
                        400.
                    } else {
                        308.
                    },
                    884.,
                )
        } else if files {
            544.
        } else {
            445.
        });
        let alternative_width =
            secondary.map_or(0., |label| ui.c.measure(label, 14., 500).ceil() + 24.);
        let stacked =
            secondary.is_some() && alternative_width + ui.c.measure(label, 14., 600) + 161. > w;
        let extra = if stacked { 42. } else { 0. };
        let scale = ui.c.text_scale();
        let key_w = (ui.c.measure("我的修改", 13., 500).ceil() + 18.).min(w * 0.32);
        let value_w = (w - key_w - 72.).max(24.);
        let compare = self.comparison.as_deref();
        let data_h = if let Some(diff) = compare {
            let mut lines = 1;
            for value in [&diff.local, &diff.synced] {
                lines = lines.max(
                    ui.c.wrapped_lines(value, value_w, 14., 500)
                        .unwrap_or(2)
                        .clamp(1, 3),
                );
            }
            2. * (scale * 20. * lines as f32 + 14.)
        } else {
            0.
        };
        let note_h = if let Some(note) = self.description.as_deref() {
            let lines =
                ui.c.wrapped_lines(note, w - 48., 14., 400)
                    .unwrap_or(3)
                    .clamp(1, 6);
            21. * scale * lines as f32
        } else {
            0.
        };
        let h = if self.description.is_some() {
            (134. + note_h + extra + data_h + if compare.is_some() { 10. } else { 0. })
                .min(b.h - 12.)
        } else if files {
            let banner_extra = if self.review_banner.is_some() { 44. } else { 36. };
            (164. + banner_extra + self.review.len() as f32 * 56.)
                .min(540.)
                .min(b.h - 20.)
        } else if ui.c.measure(&self.title, 16., 600) < w - 42. {
            139.
        } else {
            168.
        };
        let (x, y) = (
            b.mid().0 - w / 2.,
            b.mid().1
                - h / 2.
                - if self.description.is_some() {
                    16f32.min((b.h - h - 12.).max(0.) * 0.5)
                } else {
                    0.
                },
        );
        let card = r(x, y, w, h);
        ui.c.shadow(card, 15., 0, 0.12, 16, 6.);
        ui.c.round(card, 15., p.paper);
        ui.c.rim(card, 15., p.line, 0.7);
        ui.inputs.areas.push((Action::PanelBody, card));
        if let Some(note) = self.description.as_deref() {
            ui.c.text(
                r(x + 24., y + 14., w - 48., 36.),
                &self.title,
                18.,
                600,
                p.ink,
            );
            let mut top = y + 56.;
            if let Some(diff) = compare {
                let available = (h - 130. - note_h).max(48.);
                let row_h = (data_h.min(available) * 0.5).floor();
                let list = r(x + 19., top, w - 38., row_h * 2.);
                ui.c.round(list, 10., p.soft);
                ui.separator(r(list.x + 12., top + row_h, list.w - 24., 1.));
                for (label, value, ink) in [
                    ("我的修改", &diff.local, p.action),
                    ("已同步", &diff.synced, p.muted),
                ] {
                    ui.c.text(
                        r(list.x + 13., top, key_w - 6., row_h),
                        label,
                        13.,
                        500,
                        ink,
                    );
                    let lines =
                        ui.c.wrapped_lines(value, value_w, 14., 500)
                            .unwrap_or(2)
                            .clamp(1, 3);
                    let text_h = (scale * 19. * lines as f32).ceil().min(row_h - 3.);
                    ui.c.label(
                        r(
                            list.x + 13. + key_w,
                            top + (row_h - text_h) * 0.5,
                            value_w,
                            text_h,
                        ),
                        value,
                        14.,
                        500,
                        p.ink,
                        false,
                        3,
                    );
                    top += row_h;
                }
                top += 10.;
            }
            ui.c.label(
                r(x + 24., top, w - 48., (y + h - 65. - extra - top).max(1.)),
                note,
                14.,
                400,
                p.muted,
                false,
                6,
            );
        } else if files {
            ui.c.text(
                r(x + 21., y + 14., w - 42., 30.),
                &self.title,
                17.,
                600,
                p.ink,
            );
            let mut list_top = y + 52.;
            if let Some(banner) = self.review_banner.as_deref() {
                let tone = if self.review_caution {
                    if p.dark { 0xf5ac52 } else { 0xc97a16 }
                } else if p.dark {
                    0x6ee2bb
                } else {
                    0x158454
                };
                let bar = r(x + 21., list_top, w - 42., 36.);
                ui.c.round_a(bar, 9., tone, if p.dark { 0.14 } else { 0.10 });
                ui.c.text(
                    r(bar.x + 12., bar.y, bar.w - 24., bar.h),
                    banner,
                    12.5,
                    500,
                    tone,
                );
                list_top += 44.;
            }
            let list = r(x + 21., list_top, w - 42., (y + h - 104. - list_top).max(1.));
            ui.c.round(list, 9., p.canvas);
            ui.c.clip(list);
            let extent = self.review.len() as f32 * 56.;
            let max = (extent - list.h).max(0.);
            self.scroll = self.scroll.clamp(0., max);
            ui.inputs.max_scroll = max;
            for (i, (title, path)) in self
                .review
                .iter()
                .enumerate()
                .skip((self.scroll / 56.) as usize)
            {
                let top = list.y + i as f32 * 56. - self.scroll;
                if top >= list.y + list.h {
                    break;
                }
                let kept = title.starts_with("已保留原件");
                ui.c.text(
                    r(list.x + 11., top + 4., list.w - 24., 22.),
                    title,
                    13.,
                    600,
                    if kept {
                        if p.dark { 0x6ee2bb } else { 0x158454 }
                    } else {
                        p.ink
                    },
                );
                ui.c.label(
                    r(list.x + 11., top + 25., list.w - 24., 28.),
                    path,
                    12.,
                    400,
                    p.muted,
                    false,
                    2,
                );
                if i + 1 < self.review.len() {
                    ui.separator(r(list.x + 11., top + 55., list.w - 22., 1.));
                }
            }
            if max > 0. {
                let height = (list.h * list.h / extent).max(8.).min(list.h);
                ui.c.round_a(
                    r(
                        list.x + list.w - 4.,
                        list.y + (list.h - height) * self.scroll / max,
                        3.,
                        height,
                    ),
                    1.5,
                    p.muted,
                    0.55,
                );
            }
            ui.c.pop();
            ui.c.text(
                r(x + 21., y + h - 98., w - 42., 28.),
                self.review_space
                    .as_deref()
                    .unwrap_or("将移入 Windows 回收站，随时可还原。"),
                12.5,
                400,
                if self.review_caution { p.ink } else { p.muted },
            );
        } else {
            ui.c.label(
                r(x + 21., y + 24., w - 42., h - 84.),
                &self.title,
                16.,
                600,
                p.ink,
                false,
                3,
            );
        }
        let cancel = &self.entries[1].0;
        if secondary.is_none() && label.starts_with("放弃") {
            // Safe action is first in the tab order and has the primary
            // emphasis. Keep the action IDs consistent with other dialogs.
            let width = (ui.c.measure(cancel, 14., 600) + 30.).clamp(85., (w * 0.45).max(85.));
            let keep = r(x + w - width - 18., y + h - 57., width, 37.);
            ui.c.round(keep, 8., p.accent);
            ui.hit(Action::Choice(1), keep, 8.);
            ui.c.center(keep, cancel, 14., 600, 0xffffff);
            let width = (ui.c.measure(label, 14., 500) + 22.).min((keep.x - x - 24.).max(0.));
            let discard = r(keep.x - width - 8., keep.y, width, 37.);
            ui.hit(Action::Choice(0), discard, 8.);
            ui.c.center(discard, label, 14., 500, p.danger);
            return;
        }
        let cancel_width = (ui.c.measure(cancel, 14., 500) + 20.)
            .max(72.)
            .min(w * 0.42);
        let width =
            (ui.c.measure(label, 14., 600) + 30.).clamp(76., (w - cancel_width - 45.).max(76.));
        let submit = r(x + w - width - 18., y + h - 57., width, 37.);
        ui.button(
            r(submit.x - cancel_width - 8., submit.y, cancel_width, 37.),
            Action::Choice(1),
            cancel,
            false,
        );
        if let Some(alternative) = secondary {
            let button = if stacked {
                r(x + 18., submit.y - 42., w - 36., 36.)
            } else {
                r(
                    x + 18.,
                    submit.y,
                    alternative_width.min(submit.x - cancel_width - 34. - x),
                    37.,
                )
            };
            ui.button(button, Action::Choice(2), alternative, false);
        }
        let warning = !self.save_copy
            && label != "仅移除记录"
            && (self.description.is_some() || destructive(label));
        if self.review_caution {
            ui.c.round_a(submit, 8., p.danger, 0.12);
            ui.c.rim(submit, 8., p.danger, 0.85);
            ui.hit(Action::Choice(0), submit, 8.);
            ui.c.center(submit, label, 14., 600, p.danger)
        } else {
            ui.c.round(
                submit,
                8.,
                if warning {
                    if p.dark {
                        0xb82a36
                    } else {
                        p.danger
                    }
                } else {
                    p.accent
                },
            );
            ui.hit(Action::Choice(0), submit, 8.);
            ui.c.center(submit, label, 14., 600, 0xffffff)
        }
    }
}
