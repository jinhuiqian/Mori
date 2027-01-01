//! Only the open reminders sheet retains individual occurrences. The dock
//! still shows its single active ticket and never takes an action by row number.
use super::*;
use std::sync::Arc;

pub(super) struct Sheet {
    rows: Vec<Line>,
}
struct Line {
    time: String,
    alarm: Arc<alarms::Alarm>,
    open: usize,
    actions: Vec<(usize, &'static str)>,
}
fn time_label(at: i64, today: Day) -> String {
    let local = history::date(at, true);
    let date = Day::parse(&local[..10]).unwrap_or(today);
    let day = if date == today {
        "今天".to_owned()
    } else {
        date.relative(today)
    };
    format!("{day} {}", &local[11..16])
}
impl Panel {
    pub(in super::super) fn is_reminder_list(&self) -> bool {
        self.reminders.is_some()
    }
    pub(in super::super) fn reminder_list(
        alarms: Vec<alarms::Alarm>,
        today: Day,
        device: &str,
    ) -> Self {
        let mut panel = Self::new("待处理提醒");
        let mut rows = Vec::with_capacity(alarms.len());
        let owner: Arc<str> = device.into();
        for alarm in alarms {
            let alarm = Arc::new(alarm);
            let mut time = time_label(alarm.at, today);
            if alarm.at > alarm.due {
                time.push_str(" · 已推迟");
            }
            let caption = if alarm.checks {
                "查看检查清单"
            } else {
                "查看待办"
            };
            let open = panel.entries.len();
            let shown = alarm.clone();
            let peer = owner.clone();
            panel.add(
                format!("{caption}，{time}，{}", alarm.title),
                move |app, _| {
                    if app.book.current == &*peer {
                        app.open_alarm(&shown);
                    }
                },
            );
            let mut actions = Vec::with_capacity(3);
            for (label, spoken, op) in [
                ("完成", "完成", "complete"),
                ("10 分钟后", "10 分钟后提醒", "snooze"),
                ("忽略本次", "忽略本次提醒", "dismiss"),
            ] {
                if alarm.checks && op == "complete" {
                    continue;
                }
                actions.push((panel.entries.len(), label));
                let shown = alarm.clone();
                let peer = owner.clone();
                panel.add(
                    format!("{spoken}，{time}，{}", alarm.title),
                    move |app, _| {
                        if app.book.current == &*peer {
                            app.answer_alarm((*shown).clone(), op);
                        }
                    },
                );
            }
            rows.push(Line {
                alarm,
                time,
                open,
                actions,
            });
        }
        panel.reminders = Some(Sheet { rows });
        panel
    }
}
impl Sheet {
    pub(super) fn draw(&self, ui: &mut Ui, b: R, scroll: &mut f32) {
        let p = ui.p;
        let scale = ui.c.text_scale();
        let width = (b.w - 32.).min(492.);
        let inner = width - 48.;
        let dense = b.h < 440. && self.rows.len() > 1;
        let header = (36. * scale + if dense { 12. } else { 20. }).ceil();
        let line = (20. * scale).ceil();
        let button_h = (20. * scale + 12.).ceil();
        let span = |ui: &mut Ui, s: &str| ui.c.measure(s, 13., 500).ceil() + 22.;
        let done = span(ui, "完成");
        let later = span(ui, "10 分钟后");
        let skip = span(ui, "忽略本次");
        let wrap = done + later + skip + 12. > inner;
        let pad = if dense { 5. } else { 10. };
        let action_top = line * 2. + if dense { 15. } else { 23. };
        let height = (action_top
            + button_h
            + if wrap { button_h + 6. } else { 0. }
            + if dense { 7. } else { 12. })
        .ceil();
        let extent = self.rows.len() as f32 * height;
        let h = (header + extent + 9.).min(b.h - 20.);
        let plate = r(b.mid().0 - width * 0.5, b.mid().1 - h * 0.5, width, h);
        ui.layer(4, plate, 16., p.ink);
        ui.inputs.areas.push((Action::PanelBody, plate));
        let left = plate.x + 24.;
        let right = left + inner;
        let head_y = plate.y + header * 0.5;
        ui.c.icon("command:todo", left + 10., head_y, 21., None);
        let label = if self.rows.len() > 1 {
            format!("待处理提醒 · {}", self.rows.len())
        } else {
            "待办提醒".into()
        };
        ui.c.text(
            r(left + 29., plate.y, inner - 64., header),
            &label,
            16.,
            600,
            p.ink,
        );
        ui.mark(
            r(right - 25., head_y - 17., 34., 34.),
            Action::ClosePanel,
            "close",
            16.,
            p.muted,
        );
        ui.separator(r(left, plate.y + header - 1., inner, 1.));
        let list = r(
            plate.x + 10.,
            plate.y + header,
            width - 20.,
            h - header - 9.,
        );
        let limit = (extent - list.h).max(0.);
        *scroll = scroll.clamp(0., limit);
        ui.inputs.max_scroll = limit;
        ui.c.clip(list);
        for (n, item) in self
            .rows
            .iter()
            .enumerate()
            .skip((*scroll / height) as usize)
        {
            let y = list.y + n as f32 * height - *scroll;
            if y >= list.y + list.h {
                break;
            }
            let hit = |ui: &mut Ui, rect: R, index| {
                let top = rect.y.max(list.y);
                let bottom = (rect.y + rect.h).min(list.y + list.h);
                if bottom - top >= rect.h.min(22.) {
                    ui.hit(
                        Action::Choice(index),
                        r(rect.x, top, rect.w, bottom - top),
                        8.,
                    );
                }
            };
            let block = r(left - 8., y + pad - 2., inner + 16., action_top - pad);
            hit(ui, block, item.open);
            ui.c.text(
                r(left, y + pad, inner - 30., line),
                &item.time,
                12.5,
                500,
                p.muted,
            );
            ui.c.text(
                r(left, y + line + pad + 2., inner - 30., line + 2.),
                &item.alarm.title,
                15.,
                600,
                p.ink,
            );
            ui.c.icon("right", right - 10., block.mid().1, 17., Some(p.muted));
            let mut x = left;
            let mut top = y + action_top;
            for &(index, title) in &item.actions {
                let w = match title {
                    "完成" => done,
                    "10 分钟后" => later,
                    _ => skip,
                };
                if x + w > right + 0.5 && x > left {
                    x = left;
                    top += button_h + 6.;
                }
                let at = r(x, top, w, button_h);
                let ink = if title == "完成" {
                    p.action
                } else if title == "忽略本次" {
                    p.muted
                } else {
                    p.ink
                };
                if title != "忽略本次" {
                    ui.c.round(
                        at,
                        8.,
                        if title == "完成" {
                            p.selected
                        } else {
                            p.soft
                        },
                    );
                }
                if at.y >= list.y && at.y + at.h <= list.y + list.h {
                    hit(ui, at, index);
                }
                ui.c.center(at, title, 13., 500, ink);
                x += w + 6.;
            }
            if n + 1 < self.rows.len() {
                ui.separator(r(left, y + height - 1., inner, 1.));
            }
        }
        if limit > 0. {
            let thumb = (list.h * list.h / extent).max(16.);
            ui.c.round_a(
                r(
                    list.x + list.w - 2.,
                    list.y + (list.h - thumb) * *scroll / limit,
                    3.,
                    thumb,
                ),
                1.5,
                p.muted,
                0.4,
            );
        }
        ui.c.pop();
    }
}
