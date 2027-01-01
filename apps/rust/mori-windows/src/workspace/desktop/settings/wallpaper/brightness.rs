//! A drag edits an in-memory value. Only releasing the thumb writes the
//! picture's setting. Native capture loss, Escape and leaving Settings cancel it.
use super::*;
use std::time::Duration;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    VK_DOWN, VK_END, VK_HOME, VK_LEFT, VK_RIGHT, VK_UP,
};

const SLIDER: Action = Action::Setting(Button::Brightness);
const INSET: f32 = 12.;
type Level = (u128, u8);

#[derive(Default)]
pub(in crate::workspace::desktop) struct Adjustment {
    drag: Option<(f32, f32)>,
    edit: Option<Level>,
    until: Option<(u128, Instant)>,
}
impl Adjustment {
    pub(in crate::workspace::desktop) fn value(&self, saved: Option<Level>) -> Option<Level> {
        let saved = saved?;
        Some(self.edit.filter(|e| e.0 == saved.0).unwrap_or(saved))
    }
    pub(in crate::workspace::desktop) fn dragging(&self) -> bool {
        self.drag.is_some()
    }
    pub(in crate::workspace::desktop) fn saving(&self) -> bool {
        self.edit.is_some() && !self.dragging()
    }
    pub(in crate::workspace::desktop) fn preview(&mut self, current: Option<Level>) {
        self.until = current.map(|(id, _)| (id, Instant::now() + Duration::from_millis(850)));
    }
    pub(in crate::workspace::desktop) fn showing(&self, id: u128) -> bool {
        self.dragging() && self.edit.is_some_and(|e| e.0 == id)
            || self
                .until
                .is_some_and(|(key, until)| key == id && Instant::now() < until)
    }
    pub(in crate::workspace::desktop) fn cancel(&mut self) -> bool {
        if self.drag.take().is_none() {
            return false;
        }
        self.edit = None;
        self.until = None;
        true
    }
    pub(in crate::workspace::desktop) fn settled(&mut self, ok: bool) {
        if self.saving() {
            self.edit = None;
        }
        if !ok {
            self.until = None;
        }
    }
}

impl App {
    fn finish_brightness(&mut self, id: u128, value: u8) {
        let prefs = &mut self.preferences;
        prefs.light.drag = None;
        prefs.light.preview(Some((id, value)));
        if prefs.run.panel_light == Some((id, value)) || self.busy {
            prefs.light.edit = None;
            return;
        }
        prefs.light.edit = Some((id, value));
        self.request(Command::Preference(Change::PictureLight(id, value)));
        if !self.busy {
            self.preferences.light.settled(false);
        }
    }
    pub(in crate::workspace::desktop) fn brightness_pointer(
        &mut self,
        x: f32,
        y: f32,
        down: bool,
        up: bool,
    ) -> bool {
        let prefs = &mut self.preferences;
        if self.route.page != Page::Settings || self.panel.is_some() || self.switching || self.busy
        {
            return prefs.light.cancel();
        }
        let Some((id, saved)) = prefs.run.panel_light else {
            return prefs.light.cancel();
        };
        if down && self.controls.pick(x, y) == Some(SLIDER) {
            let Some((_, bounds)) = self.controls.areas.iter().find(|(a, _)| *a == SLIDER) else {
                return false;
            };
            let start = bounds.x + INSET;
            let width = (bounds.w - 2. * INSET).max(1.);
            let distance = x - (start + width * f32::from(saved) / 100.);
            // Grabbing the edge of the thumb shouldn't jump the value.
            let offset = if distance.abs() <= 8. { distance } else { 0. };
            prefs.manual_scroll();
            prefs.light.drag = Some((start + offset, width));
            prefs.light.until = None;
            self.controls.down = None;
            self.controls.hot = Some(SLIDER);
            self.controls.focus = Some(SLIDER);
        }
        let Some((start, width)) = prefs.light.drag else {
            return false;
        };
        let value = ((x - start) * 100. / width).round().clamp(0., 100.) as u8;
        if up {
            self.finish_brightness(id, value);
        } else {
            prefs.light.edit = Some((id, value));
        }
        true
    }
    pub(in crate::workspace::desktop) fn brightness_key(&mut self, key: u16) -> bool {
        if self.route.page != Page::Settings
            || self.panel.is_some()
            || self.switching
            || self.controls.focus != Some(SLIDER)
            || self.preferences.light.dragging()
        {
            return false;
        }
        let Some((id, value)) = self.preferences.run.panel_light else {
            return false;
        };
        let next = match key {
            VK_LEFT | VK_DOWN => value.saturating_sub(1),
            VK_RIGHT | VK_UP => (value + 1).min(100),
            VK_HOME => 0,
            VK_END => 100,
            _ => return false,
        };
        if !self.busy {
            self.finish_brightness(id, next);
        }
        true
    }
}

pub(in super::super) fn slider(ui: &mut Ui, b: R, value: u8, dragging: bool, enabled: bool) {
    let p = ui.p;
    let scale = ui.c.text_scale();
    let label_w = (60. * scale + 8.).min(b.w * 0.36);
    let readout = (44. * scale + 5.).min(b.w * 0.26);
    let track_w = (b.w - readout - label_w - 8.).clamp(40., 284.);
    let right = b.x + b.w;
    let hit = r(right - readout - track_w - 4., b.y + 3., track_w, b.h - 6.);
    let hot = ui.inputs.hot == Some(SLIDER) || dragging;
    ui.c.text(r(b.x, b.y, label_w, b.h), "背景亮度", 15., 500, p.ink);
    // The thumb carries hover, drag and keyboard focus. Keep the larger
    // clickable lane invisible instead of painting a second button around it.
    if enabled {
        ui.inputs.areas.push((SLIDER, hit));
    }
    let y = hit.mid().1;
    let start = hit.x + INSET;
    let width = hit.w - 2. * INSET;
    let x = start + width * (f32::from(value) / 100.);
    ui.c.round(r(start, y - 2., width, 4.), 2., p.line);
    if x > start {
        ui.c.round(r(start, y - 2., x - start, 4.), 2., p.action);
    }
    let dot = r(x - 7., y - 7., 14., 14.);
    if hot || ui.inputs.focus == Some(SLIDER) {
        ui.c.round_a(dot.inset(-4.), 11., p.action, 0.13);
    }
    ui.c.round(dot, 7., p.action);
    ui.c.round(dot.inset(if dragging { 4. } else { 3. }), 4., 0xffffff);
    ui.c.center(
        r(right - readout, b.y, readout, b.h),
        &format!("{value}%"),
        14.,
        500,
        if hot { p.action } else { p.muted },
    );
}
