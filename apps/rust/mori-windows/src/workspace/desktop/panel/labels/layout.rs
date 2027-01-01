use super::*;
use crate::graphics::blend;
use LabelAction::*;

fn field(ui: &mut Ui, b: R, person: bool, active: bool, value: &str) {
    let p = ui.p;
    let hint = if person {
        "填写相关人姓名（可选）"
    } else {
        "搜索标签，或输入名称回车新建…"
    };
    let fill = if active { p.paper } else { p.canvas };
    ui.c.round(b, 10., fill);
    ui.c.stroke_round(
        b,
        10.,
        if active { p.accent } else { p.line },
        if active { 1.5 } else { 0.8 },
    );
    let key = if person {
        "material:person_outline_rounded"
    } else {
        "search"
    };
    ui.c.icon(key, b.x + 24., b.mid().1, 18., Some(p.muted));
    let trailing = if !person && !value.is_empty() {
        38.
    } else {
        10.
    };
    let edit = r(
        b.x + 54.,
        b.mid().1 - 12.,
        (b.w - 54. - trailing).max(1.),
        24.,
    );
    if active {
        ui.inputs.edit = Some(edit);
        ui.inputs.edit_hint = Some(hint);
        ui.inputs.edit_tint = Some(fill);
        ui.inputs.areas.push((Action::Edit, b));
    } else {
        ui.hit(Action::Labels(Field(person)), b, 9.);
        let (text, color) = if value.is_empty() {
            (hint, p.muted)
        } else {
            (value, p.ink)
        };
        ui.c.text(edit, text, 15., 400, color);
    }
    if !person && !value.is_empty() {
        ui.mark(
            r(b.x + b.w - 37., b.mid().1 - 16., 32., 32.),
            Action::Labels(Clear),
            "close",
            16.,
            p.muted,
        );
    }
}

impl Panel {
    pub(in super::super) fn draw_labels(&mut self, ui: &mut Ui, area: R) {
        let Some(editor) = &self.labels else { return };
        let input = self.text.as_deref().unwrap_or_default();
        let query = if editor.person_active {
            editor.query.as_str()
        } else {
            input
        }
        .trim();
        let lower = query.to_lowercase();
        let create =
            !lower.is_empty() && !editor.names.iter().any(|name| name.to_lowercase() == lower);
        let p = ui.p;
        let has_person = editor.target.is_some();
        let width = (area.w - 36.).min(460.);
        let inner = width - 40.;
        let mut chips = vec![];
        let (mut x, mut y) = (0., 0.);
        for label in &editor.selected {
            if let Some(i) = editor.names.iter().position(|name| name == label) {
                let w = (ui.c.measure(label, 12.5, 600) + 54.).min(inner);
                if x > 0. && x + w > inner {
                    x = 0.;
                    y += 36.
                }
                chips.push((i, r(x, y, w, 30.)));
                x += w + 6.;
            }
        }
        let requested = if chips.is_empty() { 0. } else { y + 40. };
        let limit = (area.h - 16.).max(216.);
        let dense = limit < if has_person { 365. } else { 285. };
        let (heading, search, foot, row) = if dense {
            (42., 36., 47., 34.)
        } else {
            (62., 48., 70., 41.)
        };
        let person_space = if has_person {
            if dense {
                49.
            } else {
                101.
            }
        } else {
            0.
        };
        let fixed = heading + search + 10. + foot + person_space;
        // In short windows selected tags stay in the scrollable list.
        let compact = requested + fixed + row > limit;
        let chip_height = if compact { 0. } else { requested };
        let matching = editor
            .names
            .iter()
            .enumerate()
            .filter(|(_, s)| {
                (compact || !editor.selected.contains(s))
                    && (query.is_empty() || s.to_lowercase().contains(&lower))
            })
            .collect::<Vec<_>>();
        let count = matching.len() + usize::from(create);
        let extent = if count == 0 && !dense && !has_person {
            20.
        } else {
            count.max(1) as f32 * row
        };
        let h = (fixed + chip_height + extent.min(246.)).min(limit);
        let b = r(
            area.mid().0 - width / 2.,
            (area.mid().1 - h / 2. - 16.).max(area.y + 6.),
            width,
            h,
        );
        let x = b.x + 20.;
        let right = x + inner;
        ui.c.shadow(b, 16., 0, 0.13, 32, 11.);
        ui.c.round(b, 16., p.paper);
        ui.c.rim(b, 16., p.line, 0.8);
        ui.inputs.areas.push((Action::PanelBody, b));
        let title_y = b.y + if dense { 6. } else { 18. };
        ui.c.round(r(x, title_y, 30., 30.), 8., p.selected);
        ui.c.icon(
            "material:sell_outlined",
            x + 15.,
            title_y + 15.,
            16.,
            Some(p.action),
        );
        ui.c.text(
            r(x + 40., title_y, inner - 118., 30.),
            &self.title,
            20.,
            600,
            p.ink,
        );
        if !editor.selected.is_empty() {
            let badge = r(right - 66., title_y + 3., 66., 24.);
            ui.c.round(badge, 12., p.selected);
            ui.c.center(
                badge,
                &format!("已选 {}/6", editor.selected.len()),
                12.,
                600,
                p.action,
            );
        }
        if !compact {
            for (i, chip) in chips {
                let name = &editor.names[i];
                let tint = planner::tag_color(name, p.dark);
                let b = chip.offset(x, b.y + heading);
                ui.c.rim(b, 8., blend(p.paper, tint, 0.54), 0.85);
                ui.hit(Action::Choice(i + 1), b, 8.);
                ui.c.round(r(b.x + 12., b.mid().1 - 3.5, 7., 7.), 3.5, tint);
                ui.c.text(r(b.x + 25., b.y, b.w - 49., b.h), name, 12.5, 600, tint);
                ui.c.icon("close", b.x + b.w - 13., b.mid().1, 13., Some(tint));
            }
        }
        let search_y = b.y + heading + chip_height;
        field(
            ui,
            r(x, search_y, inner, search),
            false,
            !editor.person_active,
            query,
        );
        let list = r(
            x,
            search_y + search + 10.,
            inner,
            (h - fixed - chip_height).max(1.),
        );
        let max = (extent - list.h).max(0.);
        self.scroll = self.scroll.clamp(0., max);
        ui.inputs.max_scroll = max;
        if count > 0 {
            ui.c.round(list, 12., p.canvas);
            ui.c.rim(list, 12., p.line, 0.85);
        }
        ui.c.clip(list);
        let mut y = list.y - self.scroll;
        if count == 0 {
            let message = if editor.managing {
                "输入名称创建标签"
            } else if query.is_empty() {
                "输入标签名并按回车，即可快速创建并选用标签。"
            } else {
                "已选择此标签"
            };
            ui.c.text(r(x, y, inner, extent), message, 13., 400, p.muted)
        }
        if create {
            let top = y.max(list.y);
            let bottom = (y + row).min(list.y + list.h);
            if bottom > top {
                ui.hit(Action::Labels(Add), r(x, top, inner, bottom - top), 8.);
                ui.c.icon("add", x + 18., y + row / 2., 16., Some(p.action));
                ui.c.text(
                    r(x + 33., y, inner - 43., row),
                    &format!(
                        "{}「{query}」",
                        if editor.managing {
                            "新建"
                        } else {
                            "新建并选用"
                        }
                    ),
                    14.,
                    500,
                    p.action,
                );
            }
            y += row;
        }
        for (i, label) in matching {
            if y >= list.y + list.h {
                break;
            }
            let top = y.max(list.y);
            let bottom = (y + row).min(list.y + list.h);
            if bottom > top {
                let selected = editor.selected.contains(label);
                let ink = if selected { p.action } else { p.ink };
                if y > list.y {
                    ui.separator(r(x + 10., y, inner - 20., 1.));
                }
                if !editor.managing {
                    ui.hit(Action::Choice(i + 1), r(x, top, inner, bottom - top), 8.);
                }
                ui.c.round(
                    r(x + 13., y + row * 0.5 - 4., 8., 8.),
                    4.,
                    planner::tag_color(label, p.dark),
                );
                ui.c.text(r(x + 30., y, inner - 102., row), label, 14., 500, ink);
                if !editor.managing {
                    ui.c.icon(
                        if selected { "check" } else { "add" },
                        right - 18.,
                        y + row / 2.,
                        15.,
                        Some(ink),
                    );
                }
                if !selected {
                    let center = if editor.managing {
                        right - 22.
                    } else {
                        right - 51.
                    };
                    ui.hit(
                        Action::Labels(Forget(i)),
                        r(center - 16., top, 32., bottom - top),
                        7.,
                    );
                    ui.c.icon(
                        "material:delete_outline_rounded",
                        center,
                        y + row / 2.,
                        14.,
                        Some(p.muted),
                    )
                }
            }
            y += row;
        }
        ui.c.pop();
        if max > 0. {
            let track = (list.h * list.h / extent).max(12.).min(list.h);
            ui.c.round_a(
                r(
                    right - 3.,
                    list.y + (list.h - track) * self.scroll / max,
                    2.,
                    track,
                ),
                1.,
                p.muted,
                0.48,
            )
        }
        if let Some(change) = &editor.target {
            let y = list.y + list.h;
            if !dense {
                ui.separator(r(x, y + 14., inner, 1.));
                ui.c.text(r(x, y + 24., inner, 22.), "关联人", 12.5, 600, p.muted);
            }
            let person = if editor.person_active {
                input
            } else {
                change.value.person.as_str()
            };
            field(
                ui,
                r(x, y + if dense { 7. } else { 52. }, inner, search),
                true,
                editor.person_active,
                person,
            );
        }
        let primary = r(
            right - 76.,
            b.y + h - if dense { 41. } else { 52. },
            76.,
            36.,
        );
        if editor.managing {
            ui.primary(primary, Action::Choice(0), "完成", "", true);
            return;
        }
        let cancel = r(primary.x - 68., primary.y, 68., primary.h);
        ui.hit(Action::ClosePanel, cancel, 8.);
        ui.c.center(cancel, "取消", 14., 500, p.action);
        ui.primary(
            primary,
            Action::Choice(0),
            if self.saving_details {
                "保存中…"
            } else if has_person {
                "保存"
            } else {
                "应用"
            },
            "",
            true,
        )
    }
}
