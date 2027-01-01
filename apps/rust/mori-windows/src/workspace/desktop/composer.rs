//! Layout and commands for the daily composer and in-place editor.
use super::*;
mod attachments;
mod memory;
pub(super) use attachments::DraftFiles;
pub(super) use memory::CalendarDrafts;
fn editor_lines(c: &mut Canvas, text: &str, width: f32, limit: usize) -> usize {
    if text.is_empty() {
        return 1;
    }
    let visual = c
        .wrapped_lines(text, width.max(1.), 16., 400)
        .map_or(limit, usize::from);
    let explicit = text.lines().take(limit).count() + usize::from(text.ends_with(['\n', '\r']));
    visual.max(explicit).clamp(1, limit)
}
fn inline_time(minute: i32, width: f32, scale: f32) -> f32 {
    let stamp = 23. + 45. * scale;
    if minute >= 0 && width >= 335. + stamp {
        stamp
    } else {
        0.
    }
}
impl App {
    pub(super) fn inline_height(
        &self,
        c: &mut Canvas,
        width: f32,
        base: f32,
        available: f32,
        inset: f32,
    ) -> f32 {
        let s = c.text_scale();
        let time = inline_time(self.editing.as_ref().map_or(-1, |e| e.minute), width, s);
        let lines = editor_lines(c, &self.input, width - 148. - time, 8);
        let padding = 18. + inset;
        let row = (24. * s).round();
        (row * lines as f32 + padding)
            .max(base.min(8. * row + padding))
            .min(available.max(48.))
    }
    pub(super) fn composing_line(&mut self, ui: &mut Ui, b: R, allow_inline: bool) -> f32 {
        let p = ui.p;
        let right = b.x + b.w;
        let editing = self.editing.as_ref();
        if editing.is_some() && !allow_inline {
            return self.detached_editor(ui, b);
        }
        let text = editing.map_or(self.input.as_str(), |e| e.previous.as_str());
        let draft = self.draft.as_ref().filter(|_| editing.is_none());
        let pending_photo = self.photos.preparing;
        let has_files = pending_photo || !self.staged.is_empty();
        let has_input = !text.trim().is_empty() || has_files;
        let show_save = has_input && editing.is_none();
        let scale = ui.c.text_scale();
        let save_w = if show_save {
            65. + 28. * (scale - 1.)
        } else {
            0.
        };
        let has_detail = draft.is_some_and(|v| v.meta())
            || !self.draft_labels.is_empty()
            || !self.draft_person.is_empty();
        // Inline #tags are predictions. Only explicitly selected chips
        // occupy the toolbar and require its own line on a wide desktop.
        let wrap = b.w < 21. + 495. * scale || !self.draft_labels.is_empty();
        let tag_w = 67.5 + 26. * (scale - 1.);
        let person_w = 86f32.max(28. + 39. * scale);
        let tools = if b.w < 334. + 54. * (scale - 1.) {
            132.
        } else {
            54. + tag_w + person_w
        };
        let tools_h = if tools < 190. {
            32.
        } else {
            ((18. * scale).round() + 10.).max(32.)
        };
        let width = (b.w - if wrap { 50. } else { tools + save_w + 50. }).max(1.);
        let lines = editor_lines(ui.c, text, width, 6);
        let tall = b.h >= 230.;
        let extra = has_detail || lines > 1;
        let extra_height = if extra && (!wrap || tall) { 35. } else { 0. };
        let row_h = (24. * scale).round();
        let fixed = 14. + if wrap { tools_h } else { 0. } + extra_height;
        let text_h = if tall {
            (lines as f32 * row_h).min((b.h - fixed - 58.).max(row_h))
        } else {
            row_h
        };
        let y = b.y;
        let editor_h = if wrap {
            text_h + tools_h
        } else {
            text_h.max(tools_h)
        };
        let bar_y = y + editor_h + 13.;
        let base = editor_h + 14. + extra_height;
        let strip = attachments::Strip::layout(
            ui.c,
            r(
                b.x + 13.,
                y + base - 1.,
                b.w - 26.,
                (b.h - base - 60.).clamp(28., 184.),
            ),
            &self.staged,
            pending_photo,
        );
        let height = base + strip.height;
        let field = r(
            b.x + 42.,
            y + 7. + if wrap { 0. } else { (editor_h - text_h) * 0.5 },
            width,
            text_h,
        );
        let body = r(b.x, y, b.w, height);
        let focused = self.edit_focused && editing.is_none() && self.panel.is_none();
        if !focused {
            ui.c.round_a(body, 11., p.canvas, 0.57)
        }
        ui.c.rim(
            body,
            11.,
            if focused {
                crate::graphics::blend(p.line, p.accent, 0.42)
            } else {
                p.line
            },
            if focused { 1. } else { 0.8 },
        );
        ui.c.material("add_rounded", b.x + 23., field.mid().1, 20., p.action);
        let intro = "添加待办，输入时间可设提醒";
        let hint = if self.first_open && self.selected == self.today
            && field.w >= ui.c.measure(intro, 16., 400) {
            intro
        } else {
            "添加待办"
        };
        if text.is_empty() && !focused {
            ui.c.text(
                r(
                    field.x,
                    field.mid().1 - (22. * scale).round() * 0.5 - 0.35,
                    field.w,
                    (22. * scale).round(),
                ),
                hint,
                16.,
                400,
                p.muted,
            )
        }
        // While a dialog owns the native editor, keep the draft visible
        // underneath it instead of leaving a blank space until dismissal.
        if editing.is_some() || self.panel.is_some() && !text.is_empty() {
            ui.c.label(field, text, 16., 400, p.ink, false, lines as u8);
        }
        if editing.is_some() {
            ui.hit(Action::Composer, body, 10.);
        } else if self.loaded {
            ui.inputs.edit = Some(field);
            ui.inputs.edit_hint = Some(hint);
            ui.inputs.edit_tint = Some(if focused {
                p.paper
            } else {
                crate::graphics::blend(p.paper, p.canvas, 0.57)
            });
            ui.inputs.areas.push((
                Action::Edit,
                if wrap {
                    r(b.x + 2., y + 2., b.w - 4., text_h + 16.)
                } else {
                    r(b.x + 2., y + 2., width + 39., text_h + 17.)
                },
            ));
        }
        let tx = if wrap {
            b.x + 13.
        } else {
            right - tools - save_w
        };
        let ty = if wrap {
            y + 7. + text_h + (tools_h - 32.) * 0.5
        } else {
            field.mid().1 - 16.
        };
        let attach = r(tx, ty, 32., 32.);
        if editing.is_none() && !self.busy {
            ui.hit(Action::Attach, attach, 7.)
        }
        ui.c.icon(
            "material:attach_file_rounded",
            attach.mid().0,
            attach.mid().1,
            18.,
            Some(p.muted),
        );
        let mut left = tx + 36.;
        for (key, art, caption) in [
            ('#', "material:sell_outlined", "标签"),
            ('@', "material:person_outline_rounded", "关联人"),
        ] {
            let compact = tools < 190.;
            let w = if compact {
                44.
            } else if key == '#' {
                tag_w
            } else {
                person_w
            };
            let hit_h = ((18. * scale).round() + 10.).min(tools_h);
            let hit = r(left, ty + 16. - hit_h * 0.5, w - 4., hit_h);
            if editing.is_none() && !self.busy {
                ui.hit(Action::Insert(key), hit, 6.)
            }
            let selected = if key == '#' {
                !self.draft_labels.is_empty()
            } else {
                !self.draft_person.is_empty()
            };
            let tint = if selected { p.action } else { p.muted };
            ui.c.icon(
                art,
                if compact {
                    hit.mid().0
                } else {
                    left + if key == '#' { 17. } else { 15. }
                },
                hit.mid().1,
                16.,
                Some(tint),
            );
            if !compact {
                let pad = if key == '#' { 28.5 } else { 26.5 };
                ui.c.text(
                    r(left + pad, hit.y, w - pad, hit.h),
                    caption,
                    13.,
                    500,
                    tint,
                )
            }
            left += w;
        }
        if show_save {
            let save = r(
                right - save_w + 2.,
                ty + 16. - tools_h * 0.5 + 1.5,
                save_w - 10.,
                tools_h - 3.,
            );
            ui.primary(
                save,
                Action::Save,
                "保存",
                "",
                self.loaded && draft.is_some() && !self.busy && !self.photos.preparing,
            )
        }
        if extra && (!wrap || tall) {
            let fy = if wrap { ty + 35. } else { bar_y };
            let mut x = b.x + 13.;
            if let Some(d) = draft.filter(|d| !d.badge.is_empty()) {
                let w =
                    (ui.c.measure(&d.badge, 13., 600).ceil() + 52.).min((right - x - 38.).max(48.));
                let badge = r(x, fy, w, 29.);
                ui.c.round(badge, 8., p.selected);
                ui.c.rim(
                    badge,
                    8.,
                    crate::graphics::blend(p.paper, p.accent, 0.28),
                    1.,
                );
                ui.c.material("auto_awesome_rounded", x + 16.5, fy + 14.5, 13., p.action);
                ui.c.text(
                    r(x + 28., fy, (w - 51.).max(1.), 29.),
                    &d.badge,
                    13.,
                    600,
                    p.action,
                );
                ui.c.icon("close", x + w - 13.5, fy + 14.5, 13., Some(p.muted));
                if editing.is_none() && !self.busy {
                    ui.hit(Action::Dismiss, r(x + w - 26., fy + 1., 26., 27.), 7.);
                }
                x += w + 6.;
            }
            let labels = draft.map_or(&self.draft_labels, |d| &d.labels);
            let person = draft.map_or(self.draft_person.as_str(), |d| d.person.as_str());
            for (prefix, value) in labels
                .iter()
                .map(|s| ('#', s.as_str()))
                .chain((!person.is_empty()).then_some(('@', person)))
            {
                if x + 60. > right {
                    break;
                }
                let title = format!("{prefix}{value}");
                let w = (ui.c.measure(&title, 13., 600).ceil() + 18.).min(right - x - 40.);
                let pill = r(x, fy, w, 29.);
                ui.c.round(pill, 8., p.soft);
                ui.c.rim(pill, 8., p.line, 0.75);
                ui.c.center(
                    pill,
                    &title,
                    13.,
                    600,
                    if prefix == '@' { p.action } else { p.muted },
                );
                x += w + 6.;
            }
            if editing.is_none() {
                if lines > 1 && x + 105. < right {
                    for (i, (a, t)) in [(Action::Format(false), "B"), (Action::Format(true), "≡")]
                        .into_iter()
                        .enumerate()
                    {
                        let mark = r(right - 99. + i as f32 * 31., fy, 30., 27.);
                        ui.hit(a, mark, 6.);
                        ui.c.center(mark, t, 15., 600, p.muted)
                    }
                }
                if has_input && !has_files && lines > 1 {
                    ui.mark(
                        r(right - 34., fy, 28., 27.),
                        Action::SetRoutine,
                        "material:event_repeat_rounded",
                        16.,
                        p.muted,
                    )
                }
            }
        }
        if has_files {
            strip.paint(
                ui,
                &mut self.draft_files,
                &self.staged,
                self.loaded && !self.busy && editing.is_none(),
            )
        }
        height
    }
    fn detached_editor(&self, ui: &mut Ui, b: R) -> f32 {
        let p = ui.p;
        let mut field = r(b.x, b.y, b.w, (b.h - 91.).clamp(41., 96.));
        ui.c.rim(field, 9., p.accent, 1.);
        ui.inputs.areas.push((Action::Edit, field));
        ui.inputs.edit = Some(field.inset(8.));
        field.y += field.h + 5.;
        field.h = 32.;
        if !self.busy {
            ui.button(r(b.x, field.y, 61., 31.), Action::Remove, "删除", false);
            ui.button(
                r(b.x + b.w - 141., field.y, 66., 31.),
                Action::Cancel,
                "取消",
                false,
            );
        }
        ui.primary(
            r(b.x + b.w - 70., field.y, 70., 31.),
            Action::Save,
            "保存",
            "",
            self.draft.is_some() && !self.busy,
        );
        field.y + field.h - b.y
    }
    pub(super) fn inline_edit(&self, ui: &mut Ui, line: R) {
        let Some(edit) = self.editing.as_ref() else {
            return;
        };
        let p = ui.p;
        ui.c.round(line, 8., p.selected);
        ui.c.round(r(line.x + 1., line.y + 3., 2., line.h - 6.), 1., p.accent);
        let x = line.x + line.w - 105.;
        let time = inline_time(edit.minute, line.w, ui.c.text_scale());
        if time > 0. {
            let stamp = r(
                x - time,
                line.y + 8.,
                time - 3.,
                (18. * ui.c.text_scale()).max(28.),
            );
            if !self.busy {
                ui.hit(Action::ClearTime, stamp, 7.)
            }
            ui.c.text(
                r(stamp.x + 4., stamp.y, time - 22., stamp.h),
                &draft::minute(edit.minute),
                12.5,
                500,
                p.action,
            );
            ui.c.icon(
                "close",
                stamp.x + time - 12.,
                stamp.mid().1,
                11.,
                Some(p.muted),
            )
        }
        let width = x - line.x - 43. - time;
        let edit_rect = r(line.x + 39., line.y + 8., width, line.h - 18.);
        ui.inputs.edit = Some(edit_rect);
        ui.inputs.edit_tint = Some(p.selected);
        ui.inputs.areas.push((Action::Edit, edit_rect));
        ui.c.round(
            r(edit_rect.x, line.y + line.h - 8., width, 1.),
            0.,
            p.accent,
        );
        if !self.busy {
            for (i, (a, key)) in [
                (Action::Remove, "material:delete_outline_rounded"),
                (Action::Cancel, "close"),
                (Action::Save, "check"),
            ]
            .into_iter()
            .enumerate()
            {
                if a == Action::Save && self.draft.is_none() {
                    continue;
                }
                ui.mark(
                    r(x + i as f32 * 33., line.y + 6., 32., 31.),
                    a,
                    key,
                    16.,
                    if a == Action::Save { p.action } else { p.muted },
                )
            }
        }
    }
}
