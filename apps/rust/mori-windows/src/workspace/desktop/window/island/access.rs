//! Non-activating taskbar surfaces have no standard child buttons. Use the
//! workspace's lazy UIA provider, with the same visible regions and identity
//! checks as mouse input. No key hook and no focus transfer on hover.
use super::*;

pub(in super::super) const OBJECT: u32 = WM_APP + 0x793;
pub(in super::super) const FOCUS: u32 = WM_APP + 0x794;
pub(in super::super) const INVOKE: u32 = WM_APP + 0x795;
pub(in super::super) const KEY: u32 = WM_APP + 0x796;
pub(in super::super) const LOST: u32 = WM_APP + 0x797;

pub(super) fn handled(key: u16) -> bool {
    matches!(
        key,
        VK_TAB
            | VK_LEFT
            | VK_UP
            | VK_RIGHT
            | VK_DOWN
            | VK_ESCAPE
            | VK_RETURN
            | VK_SPACE
            | VK_PRIOR
            | VK_NEXT
    )
}
struct Scene {
    bounds: [i32; 4],
    scale: f32,
    buttons: Vec<ui::AccessibleButton>,
    name: String,
    version: u64,
}
impl Scene {
    fn select(&self, current: Hit, backward: bool) -> Option<&ui::AccessibleButton> {
        let len = self.buttons.len();
        if len == 0 {
            return None;
        }
        let index = self.buttons.iter().position(|b| b.hit == current);
        let next = if backward {
            (index.unwrap_or(0) + len - 1) % len
        } else {
            index.map_or(0, |i| (i + 1) % len)
        };
        self.buttons.get(next)
    }
    fn center(&self, button: &ui::AccessibleButton) -> POINT {
        let [x, y, w, h] = button.bounds;
        POINT {
            x: self.bounds[0] + ((x + w * 0.5) * self.scale).floor() as i32,
            y: self.bounds[1] + ((y + h * 0.5) * self.scale).floor() as i32,
        }
    }
}
impl Island {
    fn surface(&self, w: HWND) -> Option<&Surface> {
        self.face.iter().chain(&self.popup).find(|s| s.w == w)
    }
    pub(super) fn forget_focus(&self) {
        for s in self.face.iter().chain(&self.popup) {
            s.focused.set(Hit::None)
        }
    }
    pub(super) fn focused_hit(&self) -> Option<Hit> {
        self.popup
            .iter()
            .chain(&self.face)
            .map(|s| s.focused.get())
            .find(|h| *h != Hit::None)
    }
    fn access_scene(&self, w: HWND) -> Option<Scene> {
        if self.face.as_ref().is_some_and(|s| s.w == w) {
            let buttons = self.layout.accessible_buttons(&self.track, self.recording);
            let version = self.recording.map_or(self.track.id, |r| r.id as u64);
            return Some(Scene {
                bounds: self.anchor,
                scale: 1.,
                buttons,
                name: "Mori 任务栏".into(),
                version,
            });
        }
        let panel = self.animation.panel;
        if !self.popup.as_ref().is_some_and(|s| s.w == w) || !self.animation.interactive(panel) {
            return None;
        }
        let scale = self.layout.dpi.max(96) as f32 / 96.;
        let width = (self.area[2] - self.area[0]) as f32 / scale;
        let (name, buttons, version) = match panel {
            Panel::Computer => {
                let rev = self.devices.control_revision();
                if self.presented != Some((panel, self.area, rev)) {
                    return None;
                }
                ("设备与音频", self.devices.accessible_buttons(width), rev)
            }
            Panel::Player => ("音乐", self.track.accessible_buttons(width), self.track.id),
            Panel::Transfer => {
                let detail = self.transfer.details.as_ref()?;
                (
                    "传输进度",
                    detail.accessible_buttons(width),
                    detail.state.ticket() as u64,
                )
            }
            _ => return None,
        };
        Some(Scene {
            bounds: self.area,
            scale,
            buttons,
            name: name.into(),
            version,
        })
    }
    unsafe fn sync_surface(&self, s: &Surface, tree: &automation::Tree) {
        if IsWindowVisible(s.w) != 0 {
            if let Some(view) = self.access_scene(s.w) {
                let focus = s.focused.get();
                if !view.buttons.iter().any(|b| b.hit == focus) {
                    s.focused.set(Hit::None)
                }
                tree.publish_island(
                    view.bounds,
                    view.scale,
                    &view.buttons,
                    view.version,
                    s.focused.get(),
                    view.name,
                );
                return;
            }
        }
        s.focused.set(Hit::None);
        tree.invalidate();
    }
    pub(super) unsafe fn sync_access(&self) {
        for surface in self.face.iter().chain(&self.popup) {
            if let Ok(reader) = surface.reader.try_borrow() {
                if let Some(tree) = reader.as_ref() {
                    self.sync_surface(surface, tree)
                }
            }
        }
    }
}

impl Host {
    pub(in super::super) unsafe fn island_object(&self, from: HWND, wp: usize) -> Option<isize> {
        if self.locked.get() {
            return None;
        }
        let provider = {
            let island = self.island.try_borrow().ok()?;
            let s = island.surface(from)?;
            if IsWindowVisible(s.w) == 0
                || GetWindowLongPtrW(s.w, GWLP_USERDATA) != self.hwnd as isize
            {
                return None;
            }
            let mut reader = s.reader.try_borrow_mut().ok()?;
            let tree = reader.get_or_insert_with(|| automation::Tree::new(from));
            island.sync_surface(s, tree);
            tree.provider_for_island()
        };
        Some(automation::return_island(from, wp, &provider))
    }
    pub(in super::super) unsafe fn island_access(&self, from: HWND, message: u32, param: isize) {
        if self.locked.get() {
            return;
        }
        let Ok(mut state) = self.island.try_borrow_mut() else {
            return;
        };
        let Some(surface) = state.surface(from) else {
            return;
        };
        if message == LOST {
            surface.focused.set(Hit::None);
            state.dirty = true;
            drop(state);
            self.island_tick();
            return;
        }
        if state.press.is_some()
            || IsWindowVisible(from) == 0
            || IsWindowEnabled(from) == 0
            || GetWindowLongPtrW(from, GWLP_USERDATA) != self.hwnd as isize
        {
            return;
        }
        let Some(view) = state.access_scene(from) else {
            return;
        };
        let current = surface.focused.get();
        let invoke;
        let button = if message == KEY {
            if GetFocus() != from {
                return;
            }
            let key = param as u16;
            match key {
                VK_ESCAPE | VK_PRIOR | VK_NEXT => {
                    if key == VK_ESCAPE {
                        if state.animation.panel != Panel::Computer || !state.devices.back() {
                            state.animation.dismiss(millis());
                        }
                    } else if state.animation.panel == Panel::Computer {
                        state.devices.wheel(if key == VK_PRIOR { 1 } else { -1 });
                    } else if state.animation.panel == Panel::Player {
                        state
                            .track
                            .scroll_audio(if key == VK_PRIOR { 96 } else { -96 });
                    }
                    state.forget_focus();
                    state.dirty = true;
                    drop(state);
                    self.island_tick();
                    return;
                }
                VK_RETURN | VK_SPACE => {
                    invoke = true;
                    view.buttons.iter().find(|b| b.hit == current)
                }
                VK_TAB | VK_LEFT | VK_UP | VK_RIGHT | VK_DOWN => {
                    invoke = false;
                    view.select(
                        current,
                        matches!(key, VK_UP | VK_LEFT) || key == VK_TAB && param & (1 << 16) != 0,
                    )
                }
                _ => return,
            }
        } else {
            invoke = message == INVOKE;
            if !invoke && param == 0 {
                view.buttons.first()
            } else {
                let Ok(reader) = surface.reader.try_borrow() else {
                    return;
                };
                let Some(tree) = reader.as_ref() else { return };
                // Revalidate even when a status or queue update arrived
                // between a screen reader's request and its invocation.
                state.sync_surface(surface, tree);
                let Some((hit, version)) = tree.island_action(param as u32) else {
                    return;
                };
                if version != view.version {
                    return;
                }
                view.buttons.iter().find(|b| b.hit == hit)
            }
        };
        let Some(button) = button else { return };
        let p = view.center(button);
        let hit = if state.face.as_ref().is_some_and(|s| s.w == from) {
            state
                .layout
                .hit(p.x - state.anchor[0], p.y - state.anchor[1], &state.track)
        } else {
            state.panel_hit(p)
        };
        if hit != button.hit || hit == Hit::None {
            return;
        }
        state.forget_focus();
        if !invoke {
            surface.focused.set(hit);
            state.dirty = true;
            drop(state);
            // Only a direct request for keyboard focus may activate the
            // surface. Reading or invoking a control must never do this.
            if message == FOCUS {
                SetFocus(from);
            }
            self.island_tick();
            return;
        }
        if hit == Hit::Eyes && state.recording.is_some() {
            return;
        }
        state.dirty = true;
        let result = state.activate(from, hit, p, &self.profile_base);
        let recording = state.recording;
        drop(state);
        self.island_dispatch(result, recording);
    }
}
