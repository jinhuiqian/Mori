use super::*;
use crate::graphics::blend;

impl Timing {
    pub(in super::super) fn draw(&mut self, ui: &mut Ui, area: R, text: &str) {
        let p = ui.p;
        self.animating = false;
        let scale = ui.c.text_scale();
        let input = self.stage == Stage::Input;
        let typed = if input { self.parsed(text) } else { None };
        let minute = typed.unwrap_or(self.minute);
        let invalid = input && typed.is_none();
        let repeat = !self.schedule.routine;
        let narrow = area.w < 502. && area.h >= 496.;
        let bw = (if narrow { 342f32 } else { 528. }).min(area.w - 26.);
        let bh =
            (if narrow { 504f32 } else { 386. } - if repeat { 0. } else { 48. }).min(area.h - 14.);
        let b = r(area.mid().0 - bw / 2., area.mid().1 - bh / 2., bw, bh);
        ui.c.shadow(b, 18., 0, if p.dark { 0.37 } else { 0.15 }, 20, 7.);
        ui.c.round(b, 18., p.paper);
        ui.c.rim(b, 18., p.line, 0.9);
        ui.inputs.areas.push((Action::PanelBody, b));
        let head = if bh < 300. { 40. } else { 52. };
        let inset = if bw < 400. { 16. } else { 22. };
        let left = b.x + inset;
        let right = b.x + bw - inset;
        let cy = b.y + head / 2.;
        ui.c.material("schedule_rounded", left + 9., cy, 18., p.action);
        ui.c.text(r(left + 25., b.y, 110., head), "提醒时间", 16., 600, p.ink);
        let day = self.schedule.target.day;
        let stamp = if self.schedule.routine && self.schedule.draft.is_some() {
            format!("从 {} 起生效", day.iso())
        } else {
            format!("{}月{}日", day.month, day.day)
        };
        let tw = (ui.c.measure(&stamp, 12., 400).ceil() + 2.).min(bw - 2. * inset - 126.);
        ui.c.text(r(right - tw, b.y, tw, head), &stamp, 12., 400, p.muted);
        let foot = b.y + bh - if bh < 300. { 50. } else { 60. };
        let band = if repeat {
            if bh < 310. {
                39.
            } else {
                48.
            }
        } else {
            0.
        };
        let body_y = b.y + head;
        let body_h = (foot - body_y - band).max(86.);
        let radius = if narrow {
            ((body_h - 98.) * 0.5).min(112.)
        } else {
            ((body_h - 12.) * 0.5).min(bw * 0.218).min(102.)
        };
        let cx = if narrow { b.mid().0 } else { right - radius };
        let face_y = if narrow {
            body_y + body_h - radius - 6.
        } else {
            body_y + body_h / 2.
        };
        let columns = if narrow {
            bw - 2. * inset
        } else {
            cx - radius - left - 18.
        };
        let wide = ((columns - 20.) / 2.).min(92.).max(46.);
        let height = if narrow {
            54.
        } else {
            (wide * 0.8).clamp(48., 72.)
        };
        let x = left + (columns - wide * 2. - 20.) / 2.;
        let y = if narrow {
            body_y + 2.
        } else {
            body_y + (body_h - height - 23.) / 2.
        };
        for minutes in [false, true] {
            let active = self.minutes == minutes;
            let field = r(x + if minutes { wide + 20. } else { 0. }, y, wide, height);
            let surface = if active { p.selected } else { p.soft };
            ui.c.round(field, 11., surface);
            let color = if active && invalid {
                p.danger
            } else if active {
                p.action
            } else {
                p.line
            };
            ui.c.rim(field, 11., color, if active && input { 1.6 } else { 0.9 });
            if input && active {
                ui.inputs.areas.push((Action::Edit, field));
                ui.inputs.edit = Some(r(field.x + 5., field.mid().1 - 22., wide - 10., 44.));
                ui.inputs.edit_tint = Some(surface);
                ui.inputs.edit_hint = Some(if minutes { "分钟" } else { "小时" });
            } else {
                ui.hit(Action::Clock(TimeButton::Field(minutes)), field, 11.);
                let n = if minutes { minute % 60 } else { minute / 60 };
                ui.c.center(
                    field,
                    &format!("{n:02}"),
                    (wide * 0.45).min(32.),
                    600,
                    if active { p.action } else { p.ink },
                );
            }
            let name = match (minutes, active && invalid) {
                (true, true) => "00–59",
                (false, true) => "00–23",
                (true, _) => "分钟",
                _ => "小时",
            };
            ui.c.center(
                r(field.x, field.y + field.h + 3., wide, 22.),
                name,
                11.5,
                500,
                if active { color } else { p.muted },
            );
        }
        ui.c.center(r(x + wide, y - 1., 20., height), ":", 24., 600, p.muted);
        self.dial = dial::Dial {
            center: (cx, face_y),
            radius,
            outer: radius * 0.811,
            inner: radius * 0.515,
            outer_midnight: false,
        };
        self.draw_face(ui, p.soft, minute);
        if repeat {
            let strip = r(left, foot - band + 2., right - left, (band - 7.).min(37.));
            ui.c.round(strip, 10., p.soft);
            ui.c.rim(strip, 10., p.line, 0.75);
            let width = (strip.w - 6.) / 4.;
            for (i, freq) in Repeat::ALL.into_iter().enumerate() {
                let choice = r(
                    strip.x + 3. + i as f32 * width,
                    strip.y + 3.,
                    width,
                    strip.h - 6.,
                );
                let selected = freq == self.frequency;
                if selected {
                    ui.c.round(choice, 7., p.paper);
                    ui.c.rim(choice, 7., p.line, 0.8);
                } else {
                    ui.hit(Action::Clock(TimeButton::Repeat(freq)), choice, 7.);
                }
                ui.c.center(
                    choice,
                    freq.title(),
                    if scale > 1.3 && bw < 390. { 11.5 } else { 12.5 },
                    if selected { 600 } else { 500 },
                    if selected { p.action } else { p.muted },
                );
            }
        }
        let button_h = if bh < 310. { 32. } else { 36. };
        let button_y = (foot + b.y + bh - button_h) * 0.5;
        let ok = r(right - 78., button_y, 78., button_h);
        let cancel = r(ok.x - 72., button_y, 64., button_h);
        if self.schedule.current >= 0 {
            let clear = r(left - 5., button_y, (cancel.x - left).min(102.), button_h);
            ui.hit(Action::Clock(TimeButton::Clear), clear, 8.);
            ui.c.center(clear, "移除提醒", 13., 500, p.danger);
        }
        ui.hit(Action::ClosePanel, cancel, 8.);
        ui.c.center(cancel, "取消", 13.5, 500, p.muted);
        ui.c.round(
            ok,
            9.,
            if invalid {
                blend(p.paper, p.accent, 0.55)
            } else {
                p.accent
            },
        );
        if !invalid {
            ui.hit(Action::Clock(TimeButton::Apply), ok, 9.);
        }
        ui.c.center(ok, "确定", 13.5, 600, 0xffffff);
    }
    fn draw_face(&mut self, ui: &mut Ui, background: u32, minute: i32) {
        let p = ui.p;
        let dial = self.dial;
        let (x, y) = dial.center;
        let r0 = dial.radius;
        let dial_box = r(x - r0, y - r0, 2. * r0, 2. * r0);
        ui.c.round(dial_box, r0, background);
        let value = if self.minutes {
            minute % 60
        } else {
            minute / 60
        };
        let mut hand = dial.point(value, self.minutes);
        if let Some((start, old)) = self.transition {
            let progress = start.elapsed().as_secs_f32() / 0.19;
            if progress < 1. {
                let t = 1. - (1. - progress).powi(3);
                let a = (old.1 - y).atan2(old.0 - x);
                let b = (hand.1 - y).atan2(hand.0 - x);
                let turn = (b - a).sin().atan2((b - a).cos());
                let (sn, cs) = (a + t * turn).sin_cos();
                let distance =
                    (old.0 - x).hypot(old.1 - y) * (1. - t) + (hand.0 - x).hypot(hand.1 - y) * t;
                hand = (x + distance * cs, y + distance * sn);
                self.animating = true
            } else {
                self.transition = None
            }
        }
        let ink = if p.dark { 0x92b5ff } else { 0x2459c0 };
        let radius = if self.minutes && value % 5 != 0 {
            5.
        } else {
            (r0 * 0.15).clamp(10., 17.)
        };
        dial.draw_hand(ui.c, hand, self.minutes, ink);
        ui.c.round(r(x - 4., y - 4., 8., 8.), 4., ink);
        ui.c.round(
            r(hand.0 - radius, hand.1 - radius, radius * 2., radius * 2.),
            radius,
            ink,
        );
        let step = if self.minutes { 5 } else { 1 };
        for n in (0..if self.minutes { 60 } else { 24 }).step_by(step) {
            let (a, b) = dial.point(n, self.minutes);
            let selected = (hand.0 - a).hypot(hand.1 - b) < radius * 0.88;
            let label = if n == 0 || self.minutes {
                format!("{n:02}")
            } else {
                n.to_string()
            };
            ui.inputs.areas.push((
                Action::Clock(TimeButton::Value(n, self.minutes)),
                r(a - 12., b - 12., 24., 24.),
            ));
            ui.c.center(
                r(a - 15., b - 12., 30., 24.),
                &label,
                (r0 * 0.14).clamp(11., 16.),
                500,
                if selected {
                    if p.dark {
                        0x12294b
                    } else {
                        0xffffff
                    }
                } else if !self.minutes && (n == 0 || n > 12) {
                    p.supporting()
                } else {
                    p.ink
                },
            );
        }
        if self.minutes && value % 5 != 0 {
            ui.c.round(r(hand.0 - 2., hand.1 - 2., 4., 4.), 2., 0xffffff)
        }
    }
}
