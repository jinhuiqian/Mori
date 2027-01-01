//! Standalone status panel. Keep the actual device and endpoint identifiers
//! in one immutable snapshot. Display names and row indices are not commands.
use super::{
    snapshot::{SearchEnd, Status, Target},
    worker::*,
};
use crate::{
    desktop::Hit,
    panel_draw::{Graphics, Text as Caption, R},
    status::{Device, Endpoint as AudioEndpoint, Geometry, Status as Sheet, FIXED, PITCH},
};
use std::sync::Arc;
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ControlHit {
    Audio(bool),
    Endpoint(usize),
    Scroll,
    Secondary,
    Link(usize),
    Remove(usize),
    Confirm(usize),
    Verify(bool),
    Cancel,
    Search,
}
#[derive(Default)]
pub struct ControlCenter {
    engine: Option<Box<Monitor>>,
    data: Arc<Status>,
    active: bool,
    picker: Option<bool>,
    choosing: Option<(bool, u64)>,
    choice_error: Option<&'static str>,
    other: bool,
    confirm: Option<Vec<u16>>,
    offset: usize,
    device_offset: usize,
    search_rows: usize,
    last_rows: usize,
    wheel_remainder: i32,
    scroll_grip: Option<(u64, f32)>,
    room: i32,
    width: i32,
    serial: u64,
    // Readings can change without invalidating an endpoint's click token.
    readings: u64,
    discover: bool,
}
impl Drop for ControlCenter {
    fn drop(&mut self) {
        if let Some(m) = self.engine.take() {
            mori_island_monitor_hide(&m);
            let _ = std::thread::Builder::new()
                .name("mori-device-stop".into())
                .spawn(move || drop(m));
        }
    }
}
#[cfg(test)]
pub(in crate::devices) mod parity;
#[test]
fn paired_device_action_is_not_removal() {
    use super::Device;
    let mut c = ControlCenter::default();
    c.active = true;
    c.serial = 52;
    let d = Arc::make_mut(&mut c.data);
    d.bluetooth = 1;
    d.devices.push(Device {
        id: vec![1],
        classic: 1,
        kind: 1,
        connected: true,
        paired: true,
        battery: 79,
        ..Default::default()
    });
    assert!(!c.discover);
    assert_eq!(c.height(), FIXED + PITCH);
    assert_eq!(c.hit(287., 199., 440.), Hit::Home);
    assert_eq!(c.hit(399., 28., 440.), Hit::Exit);
    assert_eq!(c.hit(264., 170., 440.), Hit::None);
    assert_eq!(c.hit(295., 29., 440.), Hit::Control(52, ControlHit::Search));
    assert_eq!(
        c.hit(188., 80., 440.),
        Hit::Control(52, ControlHit::Link(0))
    );
    assert_eq!(
        c.hit(410., 80., 440.),
        Hit::Control(52, ControlHit::Remove(0))
    );
    let buttons = c.accessible_buttons(440.);
    assert!(buttons
        .iter()
        .any(|b| b.name.contains("断开") && b.name.contains("79%")));
    assert!(buttons.iter().any(|b| b.name.starts_with("移除配对")));
    let mut update = (*c.data).clone();
    update.devices[0].battery = 78;
    c.accept(Arc::new(update));
    assert_eq!(c.control_revision(), 52);
    c.apply(51, ControlHit::Remove(0));
    assert!(c.confirm.is_none());
    c.apply(52, ControlHit::Remove(0));
    assert!(!c.discovering());
    assert_eq!(
        c.hit(266., 80., 440.),
        Hit::Control(53, ControlHit::Confirm(0))
    );
    let after = c.accessible_buttons(440.);
    assert!(after
        .iter()
        .any(|b| b.hit == Hit::Control(53, ControlHit::Confirm(0))));
    assert!(!after
        .iter()
        .any(|b| matches!(b.hit, Hit::Control(_, ControlHit::Link(_)))));
    c.apply(53, ControlHit::Cancel);
    assert!(c.confirm.is_none());
    c.apply(54, ControlHit::Search);
    assert!(c.discover);
    c.hide();
    assert!(!c.discover && !c.active);
    assert_eq!(c.height(), FIXED + PITCH)
}
#[test]
fn endpoint_groups_and_battery_panel() {
    use super::{endpoints::Endpoint as AudioRow, Device};
    use crate::desktop::*;
    let mut center = ControlCenter::default();
    center.active = true;
    let wide = |s: &str| s.encode_utf16().collect::<Vec<_>>();
    let d = Arc::make_mut(&mut center.data);
    d.bluetooth = 1;
    d.devices.push(Device {
        id: wide("headphones"),
        name: wide("耳机"),
        kind: 1,
        classic: 8,
        battery: 90,
        paired: true,
        connected: true,
        ..Default::default()
    });
    d.devices.push(Device {
        id: wide("mouse"),
        name: wide("鼠标"),
        kind: 3,
        battery: 62,
        connected: true,
        ..Default::default()
    });
    d.speakers = vec![
        AudioRow {
            id: vec![1],
            name: wide("扬声器"),
            selected: true,
            secondary: false,
        },
        AudioRow {
            id: vec![2],
            name: wide("显示器"),
            selected: false,
            secondary: true,
        },
    ];
    let mut view = View::new().unwrap();
    let song = Track::default();
    for i in 0..2 {
        let m = Model {
            track: &song,
            recording: None,
            count: 0,
            done: 0,
            overdue: false,
            hot: Hit::None,
            pressed: Hit::None,
            motion: false,
            panel: Panel::Computer,
            lyrics: false,
            notice: "",
            devices: Some(&center),
            transfer: None,
        };
        let h = center.height();
        let (_, frame) = view
            .panel(&m, [160, h, 280, h + 36], [0, 0, 440, h], 96, 1.)
            .unwrap();
        assert!(frame[3] > h);
        if i == 0 {
            center.apply(0, ControlHit::Audio(false))
        }
    }
    assert_eq!(center.choices().collect::<Vec<_>>(), vec![Some(0), None]);
    assert_eq!(center.height(), FIXED + 2 * PITCH);
    assert_eq!(center.hit(220., 154., 440.), Hit::None);
    center.apply(1, ControlHit::Secondary);
    assert_eq!(
        center.choices().collect::<Vec<_>>(),
        vec![Some(0), None, Some(1)]
    );
    assert_eq!(
        center.hit(80., 164., 440.),
        Hit::Control(2, ControlHit::Endpoint(1))
    );
    assert_eq!(center.hit(428., 164., 440.), Hit::None);
    assert!(center
        .accessible_buttons(440.)
        .iter()
        .any(|b| b.name == "已选择，扬声器"));
    assert!(center.back());
    assert!(center.picker.is_none());
    assert!(!center.back());
}
// A Windows input profile covers mice, keyboards and gamepads. Use the
// name only as a visual hint; actions still use the actual radio identity.
fn display_kind(device: &super::Device) -> i32 {
    if device.kind == 1 || device.kind == 3 {
        return device.kind as i32;
    }
    let name = String::from_utf16_lossy(&device.name).to_lowercase();
    if name.contains("鼠标") || name.contains("mouse") {
        3
    } else if name.contains("键盘") || name.contains("keyboard") {
        4
    } else if ["手柄", "controller", "gamepad", "xbox", "dualsense"]
        .iter()
        .any(|s| name.contains(s))
    {
        2
    } else if ["耳机", "buds", "headset", "headphone", "airpods"]
        .iter()
        .any(|s| name.contains(s))
    {
        1
    } else if device.kind == 4 {
        5
    } else {
        0
    }
}
fn label(s: &[u16]) -> Caption {
    Caption {
        ptr: s.as_ptr(),
        len: s.len(),
    }
}
impl ControlCenter {
    pub fn show(&mut self, owner: usize, message: u32) {
        if self.active || owner == 0 {
            return;
        }
        if self.engine.is_none() {
            let raw = mori_island_monitor_new();
            if raw.is_null() {
                return;
            }
            self.engine = Some(unsafe { Box::from_raw(raw) })
        }
        mori_island_monitor_show(self.engine.as_ref().unwrap(), owner, message);
        self.active = true
    }
    pub fn hide(&mut self) {
        if let Some(m) = &self.engine {
            mori_island_monitor_hide(m)
        }
        if self.data.radio_ready {
            // Keep the popup's footprint during the first read, never device data.
            self.last_rows = self
                .data
                .devices
                .iter()
                .filter(|d| !d.nearby)
                .count()
                .clamp(1, 6);
        }
        self.wheel_remainder = 0;
        self.scroll_grip = None;
        self.data = Arc::default();
        self.device_offset = 0;
        self.search_rows = 0;
        self.offset = 0;
        self.active = false;
        self.other = false;
        self.picker = None;
        self.choosing = None;
        self.choice_error = None;
        self.confirm = None;
        self.discover = false;
        self.serial = self.serial.wrapping_add(1)
    }
    pub fn update(&mut self, epoch: usize) -> bool {
        let Some(data) = self.engine.as_ref().and_then(|m| m.native_read(epoch)) else {
            return false;
        };
        // The monitor can coalesce back to the frame already on screen.
        if self.data == data {
            return false;
        }
        self.accept(data);
        true
    }
    // Rendering may update battery percentages without changing a single
    // button. Only the hit map revision is relevant for a pending press.
    pub fn control_revision(&self) -> u64 {
        self.serial
    }
    fn accept(&mut self, data: Arc<Status>) {
        let prior_audio = [self.audio_enabled(false), self.audio_enabled(true)];
        let old_height = self.height();
        let old_offset = self.offset;
        let old_picker = self.picker;
        let old_discover = self.discover;
        if self.picker.is_none() {
            self.choice_error = None;
        }
        let same_controls = match self.picker {
            Some(true) => data.microphones == self.data.microphones,
            Some(false) => data.speakers == self.data.speakers,
            None => {
                data.bluetooth == self.data.bluetooth
                    && data.pairing_busy == self.data.pairing_busy
                    && data.verify_pin == self.data.verify_pin
                    && data.search_end == self.data.search_end
                    && data.devices.len() == self.data.devices.len()
                    && data
                        .devices
                        .iter()
                        .zip(&self.data.devices)
                        .all(|(d, old)| d.same_target(old))
            }
        };
        // A late sound refresh can still carry the previous receipt. Only
        // finish the search that actually has a pending pairing request.
        if data.bluetooth != 1
            || self.pairing_new() && data.search_end == Some(SearchEnd::Paired)
        {
            if self.discover {
                self.offset = self.device_offset;
            }
            self.discover = false
        }
        let anchor = if self.picker.is_none()
            && self.offset > 0
            && !same_controls
            && old_discover == self.discover
        {
            self.accessories()
                .nth(self.offset)
                .map(|(_, d)| &d.id)
                .filter(|id| !id.is_empty())
                .cloned()
        } else {
            None
        };
        // Preserve the item at the top while a USB or Bluetooth endpoint
        // appears. The underlying index is not a stable device identity.
        let leading = self.picker.and_then(|input| {
            if same_controls || self.offset == 0 {
                return None;
            }
            let index = self.choices().nth(self.offset)??;
            Some(self.sound(input).get(index)?.id.clone())
        });
        let first_read = self
            .picker
            .is_some_and(|input| self.sound(input).is_empty());
        self.data = data;
        let response = self.choosing.and_then(|(input, id)| {
            let (receipt, ok) = self.data.audio_receipts[input as usize]?;
            (receipt == id && self.picker == Some(input)).then_some(ok)
        });
        if let Some(ok) = response {
            self.choosing = None;
            if ok {
                self.leave_picker()
            } else {
                self.choice_error = Some("切换失败，请重新选择");
            }
        }
        // A USB removal, or the initial audio read, can leave nothing
        // switchable. Keep a real error visible for a failed switch.
        if self.choosing.is_none()
            && self.choice_error.is_none()
            && self
                .picker
                .is_some_and(|input| !self.has_audio_choice(input))
        {
            self.leave_picker();
        }
        if let Some(input) = self.picker {
            if let Some(id) = leading {
                let pos = self
                    .choices()
                    .position(|n| n.is_some_and(|n| self.sound(input)[n].id == id));
                if let Some(pos) = pos {
                    self.offset = pos;
                }
            } else if first_read {
                self.locate_endpoint(input);
            }
        }
        self.readings = self.readings.wrapping_add(1);
        if self.data.verify_pin.is_some() && self.picker.is_none() {
            let at = self.accessories().position(|(_, d)| d.action == 6);
            if let Some(at) = at {
                self.offset = self.offset.clamp((at + 1).saturating_sub(self.limit()), at);
            }
        } else if self.picker.is_none() && !self.discover && self.pairing_new() {
            self.offset = 0;
        } else if let Some(id) = anchor {
            let next = self.accessories().position(|(_, d)| d.id == id);
            if let Some(next) = next {
                self.offset = next;
            }
        }
        self.clamp_scroll();
        if response.is_some()
            || prior_audio != [self.audio_enabled(false), self.audio_enabled(true)]
            || self.picker != old_picker
            || !same_controls
            || old_height != self.height()
            || self.offset != old_offset
            || old_discover != self.discover
        {
            self.serial = self.serial.wrapping_add(1);
            self.scroll_grip = None;
            self.wheel_remainder = 0;
        }
    }
    fn clamp_scroll(&mut self) {
        self.offset = self.offset.min(self.total().saturating_sub(self.limit()));
        if let Some(id) = &self.confirm {
            let visible = self.available()
                && self
                    .accessories()
                    .skip(self.offset)
                    .take(self.limit())
                    .any(|(_, d)| d.id == *id && d.can_remove());
            if !visible {
                self.confirm = None;
            }
        }
    }
    fn leave_picker(&mut self) {
        self.picker = None;
        self.other = false;
        self.choosing = None;
        self.choice_error = None;
        self.offset = self
            .device_offset
            .min(self.total().saturating_sub(self.limit()));
    }
    fn sound(&self, input: bool) -> &[super::endpoints::Endpoint] {
        if input {
            &self.data.microphones
        } else {
            &self.data.speakers
        }
    }
    fn has_audio_choice(&self, input: bool) -> bool {
        !self.data.audio_ready || self.sound(input).iter().any(|item| !item.selected)
    }
    fn audio_enabled(&self, input: bool) -> bool {
        self.choosing.is_none()
            && !self.pairing_new()
            && (self.picker == Some(input) || self.has_audio_choice(input))
    }
    fn folded(&self) -> usize {
        self.picker.map_or(0, |input| {
            self.sound(input)
                .iter()
                .filter(|v| v.secondary && !v.selected)
                .count()
        })
    }
    fn choices(&self) -> impl Iterator<Item = Option<usize>> + '_ {
        let items = self.picker.map_or(&[][..], |input| self.sound(input));
        let grouped = items.iter().any(|d| !d.secondary || d.selected) && self.folded() > 0;
        items
            .iter()
            .enumerate()
            .filter(move |(_, r)| !grouped || !r.secondary || r.selected)
            .map(|(i, _)| Some(i))
            .chain(grouped.then_some(None))
            .chain(
                items
                    .iter()
                    .enumerate()
                    .filter(move |(_, r)| grouped && self.other && r.secondary && !r.selected)
                    .map(|(i, _)| Some(i)),
            )
    }
    fn locate_endpoint(&mut self, input: bool) {
        let limit = self.limit();
        let pos = self
            .choices()
            .position(|i| i.is_some_and(|i| self.sound(input)[i].selected));
        self.offset = pos.filter(|&i| i >= limit).map_or(0, |i| {
            i.saturating_sub(limit / 2)
                .min(self.total().saturating_sub(limit))
        });
    }
    fn pairing_new(&self) -> bool {
        self.data.pairing_busy && self.data.devices.iter().any(|d| matches!(d.action, 6 | 8))
    }
    pub fn pairing_in_progress(&self) -> bool {
        self.active && self.pairing_new()
    }
    pub fn pairing_feedback(&self) -> bool {
        // Keep the panel available while Windows owns the confirmation
        // prompt, including immediate failures on the search screen.
        self.active
            && self.picker.is_none()
            && (self.pairing_new() || !self.data.note.is_empty())
    }
    fn accessories(&self) -> impl Iterator<Item = (usize, &super::Device)> + '_ {
        let pairing = !self.discover && self.pairing_new();
        // Preserve the original indices as command identities even if a
        // connected accessory is above a long list of paired devices.
        let rows = self.data.devices.iter().enumerate().filter(move |(_, d)| {
            if pairing {
                matches!(d.action, 6 | 8)
            } else {
                d.nearby == self.discover
            }
        });
        rows.clone()
            .filter(|(_, d)| d.connected || d.kind >= 3)
            .chain(rows.filter(|(_, d)| !d.connected && d.kind < 3))
    }
    fn limit(&self) -> usize {
        let room = if self.room > 0 { self.room } else { 440 };
        let limit = ((room - FIXED) / PITCH).clamp(1, 6) as usize;
        if self.discover && self.search_rows > 0 {
            limit.min(self.search_rows)
        } else {
            limit
        }
    }
    fn total(&self) -> usize {
        if self.picker.is_some() {
            self.choices().count()
        } else {
            self.accessories().count()
        }
    }
    pub fn fit(&mut self, width: i32, room: i32) {
        if self.room == room && self.width == width {
            return;
        }
        self.room = room;
        self.width = width;
        self.scroll_grip = None;
        self.clamp_scroll();
        self.wheel_remainder = 0;
        self.serial = self.serial.wrapping_add(1);
    }
    fn reserved_rows(&self) -> usize {
        if self.discover {
            self.search_rows.max(1)
        } else if self.active
            && self.picker.is_none()
            && !self.data.radio_ready
            && self.data.bluetooth == 0
            && self.data.devices.is_empty()
        {
            self.last_rows.max(1)
        } else {
            1
        }
    }
    pub fn height(&self) -> i32 {
        let rows = self.total().max(self.reserved_rows());
        let h = FIXED + PITCH * rows.min(self.limit()) as i32;
        if self.room > 0 {
            h.min(self.room)
        } else {
            h
        }
    }
    fn available(&self) -> bool {
        self.data.bluetooth == 1
            && !self.data.pairing_busy
            && !self.data.devices.iter().any(super::Device::pending)
    }
    fn discovering(&self) -> bool {
        self.picker.is_none() && self.confirm.is_none() && self.available()
    }
    fn retry_search(&self) -> bool {
        self.discover && self.data.search_end == Some(SearchEnd::Interrupted)
    }
    fn search_label(&self) -> &'static str {
        if self.retry_search() {
            "重新查找"
        } else if self.discover {
            "停止查找"
        } else {
            "查找设备"
        }
    }
    fn caption(&self, input: bool) -> std::borrow::Cow<'_, [u16]> {
        let options = self.sound(input);
        let text: &str = if let Some(item) = options.iter().find(|e| e.selected) {
            return std::borrow::Cow::Borrowed(&item.name);
        } else if !self.data.audio_ready {
            "正在读取…"
        } else if !options.is_empty() {
            "选择设备"
        } else if input {
            "无麦克风"
        } else {
            "无输出设备"
        };
        std::borrow::Cow::Owned(text.encode_utf16().collect())
    }
    fn device_label(&self, d: &super::Device) -> Vec<u16> {
        let mut name = String::from_utf16_lossy(&d.name).replace(['\n', '\r'], " ");
        if d.kind == 3 {
            name.push_str(" · 2.4G")
        } else if d.paired && !d.id.is_empty() {
            let mut number = 1;
            let mut duplicate = false;
            for other in self
                .data
                .devices
                .iter()
                .filter(|v| v.paired && !v.id.is_empty() && v.id != d.id && v.name == d.name)
            {
                duplicate = true;
                number += usize::from(other.id < d.id);
            }
            if duplicate {
                name = format!("{number} · {name}")
            }
        }
        name.encode_utf16().collect()
    }
    /// Escape closes only the active subview, preserving the device panel.
    pub fn back(&mut self) -> bool {
        if let Some(input) = self.picker {
            if self.choosing.is_some() {
                self.leave_picker();
                self.serial = self.serial.wrapping_add(1);
            } else {
                self.apply(self.serial, ControlHit::Audio(input));
            }
            true
        } else if self.data.verify_pin.is_some() {
            self.apply(self.serial, ControlHit::Verify(false));
            true
        } else if self.discover {
            if self.retry_search() {
                self.discover = false;
                self.offset = self.device_offset;
                self.clamp_scroll();
                self.serial = self.serial.wrapping_add(1);
            } else {
                self.apply(self.serial, ControlHit::Search);
            }
            true
        } else if self.confirm.is_some() {
            self.apply(self.serial, ControlHit::Cancel);
            true
        } else {
            false
        }
    }
    pub fn wheel_at(&mut self, raw: i32, y: f32) -> bool {
        let rows = Geometry::new(self.width as f32, self.height() as f32).rows(self.limit());
        if y < rows.y || y >= rows.bottom() {
            self.wheel_remainder = 0;
            return false;
        }
        self.wheel_delta(raw)
    }
    pub fn start_scroll(&mut self, serial: u64, y: f32) -> bool {
        if !self.active || self.serial != serial || self.choosing.is_some() {
            return false;
        }
        let layout = Geometry::new(self.width as f32, self.height() as f32);
        let Some(thumb) = layout.scroll_thumb(self.total(), self.limit(), self.offset) else {
            return false;
        };
        let dy = if (thumb.y..thumb.bottom()).contains(&y) {
            y - thumb.y
        } else {
            thumb.h * 0.5
        };
        self.scroll_grip = Some((serial, dy));
        self.wheel_remainder = 0;
        self.drag_scroll(y);
        true
    }
    pub fn drag_scroll(&mut self, y: f32) -> bool {
        let Some((serial, grip)) = self.scroll_grip else {
            return false;
        };
        if serial != self.serial || !self.active {
            self.scroll_grip = None;
            return false;
        }
        let grid = Geometry::new(self.width as f32, self.height() as f32);
        let total = self.total();
        let visible = self.limit();
        let Some(thumb) = grid.scroll_thumb(total, visible, self.offset) else {
            return false;
        };
        let rows = grid.rows(visible);
        let distance = (rows.h - thumb.h).max(1.);
        let next = (((y - grip - rows.y) / distance).clamp(0., 1.) * (total - visible) as f32)
            .round() as usize;
        if next == self.offset {
            return false;
        }
        self.offset = next;
        self.confirm = None;
        self.serial = self.serial.wrapping_add(1);
        self.scroll_grip = Some((self.serial, grip));
        true
    }
    pub fn end_scroll(&mut self) {
        self.scroll_grip = None;
    }
    pub fn wheel(&mut self, step: i32) {
        self.wheel_remainder = 0;
        self.wheel_delta(step.signum() * 120);
    }
    pub fn wheel_delta(&mut self, raw: i32) -> bool {
        if self.scroll_grip.is_some_and(|v| v.0 == self.serial) {
            return false;
        }
        let end = self.total().saturating_sub(self.limit());
        if end == 0 || (self.offset == 0 && raw > 0) || (self.offset == end && raw < 0) {
            self.wheel_remainder = 0;
            return false;
        }
        if self.wheel_remainder.signum() != raw.signum() {
            self.wheel_remainder = 0;
        }
        let delta = self.wheel_remainder.saturating_add(raw);
        self.wheel_remainder = delta % 120;
        let next = (self.offset as i32 - delta / 120).clamp(0, end as i32) as usize;
        if next == self.offset {
            return false;
        }
        self.offset = next;
        self.confirm = None;
        self.serial = self.serial.wrapping_add(1);
        true
    }
    fn targets(&self, w: f32, mut emit: impl FnMut(Hit, R)) {
        use ControlHit::*;
        let grid = Geometry::new(w, self.height() as f32);
        let control = |kind| Hit::Control(self.serial, kind);
        emit(Hit::Home, grid.home());
        // A selection dialog must not put Quit where the user expects Close.
        if self.picker.is_none()
            && self.confirm.is_none()
            && !self.discover
            && !self.data.pairing_busy
        {
            emit(Hit::Exit, grid.exit());
        }
        for input in [false, true] {
            if self.audio_enabled(input) {
                emit(control(Audio(input)), grid.audio(input));
            }
        }
        if self.picker.is_some() {
            if self.choosing.is_some() {
                return;
            }
            for (i, choice) in self
                .choices()
                .skip(self.offset)
                .take(self.limit())
                .enumerate()
            {
                emit(control(choice.map_or(Secondary, Endpoint)), grid.row(i));
            }
            return;
        }
        if self.discovering() {
            emit(control(Search), grid.search());
        }
        if self.data.verify_pin.is_some() {
            if let Some(i) = self.accessories().skip(self.offset).take(self.limit())
                .position(|(_, d)| d.action == 6)
            {
                emit(control(Verify(true)), grid.confirm(i));
                emit(control(Verify(false)), grid.cancel(i));
            }
            return;
        }
        if !self.available() {
            return;
        }
        for (i, (n, d)) in self
            .accessories()
            .skip(self.offset)
            .take(self.limit())
            .enumerate()
        {
            if self.confirm.as_ref() == Some(&d.id) {
                emit(control(Confirm(n)), grid.confirm(i));
                emit(control(Cancel), grid.cancel(i));
                continue;
            }
            if d.can_remove() {
                emit(control(Remove(n)), grid.menu(i));
            }
            if d.can_switch() || d.can_pair() {
                emit(control(Link(n)), grid.link(i, d.can_remove()));
            }
        }
    }
    pub fn opening_button(&self, w: f32, target: Hit) -> Option<[f32; 4]> {
        if !matches!(
            target,
            Hit::Home | Hit::Control(_, ControlHit::Audio(_) | ControlHit::Search)
        ) {
            return None;
        }
        let mut bounds = None;
        self.targets(w, |hit, b| {
            if target == hit {
                bounds = Some([b.x, b.y, b.w, b.h])
            }
        });
        bounds
    }
    pub fn hit(&self, x: f32, y: f32, w: f32) -> Hit {
        if x < 0. || x >= w || y < 0. || y >= self.height() as f32 {
            return Hit::None;
        }
        if x >= w - 13. && self.choosing.is_none() && self.total() > self.limit() {
            let rows = Geometry::new(w, self.height() as f32).rows(self.limit());
            if (rows.y..rows.bottom()).contains(&y) {
                return Hit::Control(self.serial, ControlHit::Scroll);
            }
        }
        let mut hit = Hit::None;
        self.targets(w, |target, b| {
            if x >= b.x && x < b.end() && y >= b.y && y < b.bottom() {
                hit = target;
            }
        });
        hit
    }
    pub fn apply(&mut self, serial: u64, action: ControlHit) {
        use ControlHit::*;
        if serial != self.serial
            || !self.active
            || action == Scroll
            || self.choosing.is_some()
            || matches!(action,Audio(input) if !self.audio_enabled(input))
        {
            return;
        }
        self.serial = self.serial.wrapping_add(1);
        if action == ControlHit::Search && !self.discovering() {
            return;
        }
        self.wheel_remainder = 0;
        if self.picker.is_none() {
            self.choice_error = None;
        }
        let confirm = self.confirm.take();
        match action {
            Audio(input) => {
                self.choosing = None;
                self.choice_error = None;
                if self.picker.is_none() && !self.discover {
                    self.device_offset = self.offset;
                }
                self.offset = 0;
                self.other = false;
                self.picker = if self.picker == Some(input) {
                    None
                } else {
                    Some(input)
                };
                self.discover = false;
                if let Some(input) = self.picker {
                    self.locate_endpoint(input);
                } else {
                    self.offset = self
                        .device_offset
                        .min(self.total().saturating_sub(self.limit()));
                }
                if let Some(m) = &self.engine {
                    mori_island_monitor_search(m, false)
                }
            }
            Secondary => {
                self.other = !self.other;
                // Expanding at the bottom of a long list should expose
                // the newly available choices, not jump back to row one.
                let group = self.choices().position(|r| r.is_none()).unwrap_or(0);
                self.offset = if self.other {
                    group
                        .saturating_add(1)
                        .saturating_sub(self.limit().min(2) - 1)
                        .min(self.total().saturating_sub(self.limit()))
                } else {
                    self.offset.min(self.total().saturating_sub(self.limit()))
                };
            }
            Endpoint(index) => {
                let Some(input) = self.picker else { return };
                let Some(v) = self.sound(input).get(index) else {
                    return;
                };
                // A click on the current Console endpoint only dismisses
                // the picker. Multimedia may intentionally use another device.
                if v.selected {
                    self.leave_picker();
                } else if self.choosing.is_none() {
                    let accepted = self
                        .engine
                        .as_ref()
                        .and_then(|m| m.select_endpoint(input, &v.id));
                    self.choosing = accepted.map(|ticket| (input, ticket));
                    self.choice_error = accepted.is_none().then_some("设备已变化，请重新选择");
                }
            }
            Verify(yes) => {
                if let (Some(m), Some(token)) = (&self.engine, self.data.verify_pin) {
                    m.verify_pin(token, yes);
                }
            }
            Cancel => {}
            Scroll => {}
            Search => {
                if self.data.bluetooth != 1 || self.data.pairing_busy {
                    return;
                }
                let starting = !self.discover || self.retry_search();
                if let Some(m) = &self.engine {
                    if !m.search(starting) && starting {
                        return;
                    }
                }
                if starting && self.data.search_end.is_some() {
                    let data = Arc::make_mut(&mut self.data);
                    data.search_end = None;
                    data.note.clear();
                }
                if !self.discover {
                    // Keep the stop button under the pointer while a scan
                    // replaces the existing list with nearby devices.
                    self.search_rows = self.total().max(2).min(self.limit());
                    self.device_offset = self.offset;
                }
                self.discover = starting;
                self.offset = if starting {
                    0
                } else {
                    self.device_offset
                        .min(self.total().saturating_sub(self.limit()))
                };
            }
            Remove(n) => {
                if let Some(d) = self.data.devices.get(n).filter(|v| v.can_remove()) {
                    self.confirm = Some(d.id.clone())
                }
            }
            Link(n) | Confirm(n) => {
                let Some(d) = self.data.devices.get(n) else {
                    return;
                };
                let mode = if matches!(action, Confirm(_)) {
                    if confirm.as_ref() != Some(&d.id) {
                        return;
                    }
                    3
                } else if d.can_pair() {
                    2
                } else {
                    u32::from(d.connected)
                };
                if !d.command(mode) {
                    return;
                }
                if let Some(m) = &self.engine {
                    if unsafe { mori_island_monitor_change(m, &Target::from(d), mode) } {
                        let mut preview = self.data.as_ref().clone();
                        preview.pending_device(d, mode);
                        self.accept(Arc::new(preview));
                    } else {
                        self.choice_error = Some("设备状态已变化，请重新选择");
                    }
                }
            }
        }
    }
    pub fn accessible_buttons(&self, w: f32) -> Vec<crate::desktop::AccessibleButton> {
        use ControlHit::*;
        let mut out = Vec::new();
        self.targets(w, |hit, b| {
            let name = match hit {
                Hit::Home => "主窗口".into(),
                Hit::Exit => "退出 Mori".into(),
                Hit::Control(_, a) => match a {
                    Audio(input) => format!(
                        "{}，{}",
                        if input { "麦克风" } else { "声音输出" },
                        String::from_utf16_lossy(&self.caption(input))
                    ),
                    Endpoint(i) => {
                        let item = &self.sound(self.picker.unwrap())[i];
                        format!(
                            "{}{}",
                            if item.selected { "已选择，" } else { "" },
                            String::from_utf16_lossy(&item.name)
                        )
                    }
                    Secondary => format!(
                        "{}其他设备，{} 项",
                        if self.other { "收起" } else { "展开" },
                        self.folded()
                    ),
                    Search => self.search_label().into(),
                    Verify(true) => format!("{}，配对码一致", String::from_utf16_lossy(&self.data.note)),
                    Verify(false) => "取消配对".into(),
                    Cancel => "取消移除".into(),
                    Scroll => return,
                    Link(i) | Remove(i) | Confirm(i) => {
                        let d = &self.data.devices[i];
                        let verb = match a {
                            Remove(_) => "移除配对",
                            Confirm(_) => "确认从 Windows 移除配对",
                            _ if d.can_pair() => "配对",
                            _ if d.connected => "断开",
                            _ => "连接",
                        };
                        let mut title = format!(
                            "{verb}，{}",
                            String::from_utf16_lossy(&self.device_label(d))
                        );
                        if matches!(a, Link(_)) && d.connected && (0..=100).contains(&d.battery) {
                            title.push_str(&format!("，电量 {}%", d.battery));
                        }
                        title
                    }
                },
                _ => return,
            };
            out.push(crate::desktop::AccessibleButton::new(
                hit,
                name,
                [b.x, b.y, b.w, b.h],
            ));
        });
        out
    }
    pub(crate) fn paint_key(&self) -> (u64, u64) {
        (self.serial, self.readings)
    }
    pub(crate) fn paint(&self, g: &Graphics, w: f32, hot: Hit) -> Option<()> {
        let s = &self.data;
        let h = self.height() as f32;
        let grid = Geometry::new(w, h);
        let output = self.caption(false);
        let input = self.caption(true);
        let total = self.total();
        let mut shown = total.saturating_sub(self.offset).min(self.limit());
        let mut devices = [Device::default(); 12];
        let mut endpoints = [AudioEndpoint::default(); 6];
        let mut names = Vec::with_capacity(shown.max(1));
        let mut labels = Vec::with_capacity(shown);
        let group = if self.picker.is_some() && self.folded() > 0 {
            format!("其他设备 · {}", self.folded())
                .encode_utf16()
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        if let Some(input) = self.picker {
            for (i, row) in self.choices().skip(self.offset).take(shown).enumerate() {
                let item = row.and_then(|n| self.sound(input).get(n));
                endpoints[i] = AudioEndpoint {
                    area: grid.row(i),
                    name: item.map_or_else(|| label(&group), |r| label(&r.name)),
                    selected: item.is_some_and(|v| v.selected),
                    group: item.is_none(),
                };
            }
        } else if shown == 0 {
            let message = if self.retry_search() {
                "蓝牙查找已中断"
            } else if self.discover {
                "请让耳机或手柄进入配对模式"
            } else if !s.radio_ready && s.bluetooth == 0 {
                "正在读取设备…"
            } else if s.bluetooth == 1 {
                "暂无已配对的设备"
            } else if s.bluetooth == 2 {
                "请在 Windows 中开启蓝牙"
            } else {
                "未检测到可用的蓝牙适配器"
            };
            names.push(message.encode_utf16().collect::<Vec<_>>());
            devices[0] = Device {
                present: true,
                header: true,
                name: label(&names[0]),
                ..Default::default()
            };
            shown = self.reserved_rows().min(self.limit());
        } else {
            for (i, (_, d)) in self.accessories().skip(self.offset).take(shown).enumerate() {
                names.push(self.device_label(d));
                let action = match d.action {
                    1 => "连接中…",
                    2 => "断开中…",
                    3 => "唤醒后重试",
                    4 => "未连上 · 重试",
                    5 => "未断开 · 重试",
                    6 => "配对中…",
                    7 => "移除中…",
                    8 => "连接中…",
                    _ if d.can_pair() => "配对",
                    _ if d.connected => "断开",
                    _ => "连接",
                };
                labels.push(action.encode_utf16().collect::<Vec<_>>());
                devices[i] = Device {
                    name: label(names.last()?),
                    action: label(labels.last()?),
                    kind: display_kind(d),
                    peripheral: matches!(d.kind, 3 | 4),
                    battery: d.battery,
                    present: true,
                    connected: d.connected,
                    removable: d.can_remove(),
                    confirm: self.confirm.as_ref() == Some(&d.id)
                        || d.action == 6 && s.verify_pin.is_some(),
                    disconnect: d.can_disconnect() && d.action != 7,
                    actionable: d.can_pair() || d.can_switch() || d.pending(),
                    pending: d.pending(),
                    error: matches!(d.action, 3..=5),
                    nearby: d.nearby,
                    ..Default::default()
                };
            }
        }
        let connected = s
            .devices
            .iter()
            .filter(|d| d.connected && !d.nearby)
            .count();
        let subtitle = match s.bluetooth {
            1 if self.retry_search() => String::new(),
            1 if self.discover && total > 0 => format!("发现 {total} 台"),
            1 if self.discover => "正在查找…".into(),
            1 if connected > 0 => format!("已连接 {connected} 台"),
            1 => "已开启".into(),
            2 => "已关闭".into(),
            _ if s.radio_ready => "暂不可用".into(),
            _ => String::new(),
        }
        .encode_utf16()
        .collect::<Vec<_>>();
        let search = self.search_label().encode_utf16().collect::<Vec<_>>();
        let issue = self
            .choice_error
            .map(|text| text.encode_utf16().collect::<Vec<_>>());
        let working = self.choosing.map(|(input, _)| {
            (if input {
                "正在切换麦克风…"
            } else {
                "正在切换输出…"
            })
            .encode_utf16()
            .collect::<Vec<_>>()
        });
        let sheet = Sheet {
            reserved: [-1; 6],
            columns: 1,
            total: total as i32,
            visible: shown as i32,
            row: self.offset as i32,
            picker: self.picker.map_or(-1, i32::from),
            first: self.offset as i32,
            choices: total as i32,
            endpoint_rows: shown as i32,
            bluetooth_on: s.bluetooth == 1,
            busy: !self.available(),
            ready: s.audio_ready,
            expanded: self.other,
            discover: self.discovering(),
            scanning: self.discover,
            removing: self.confirm.is_some() || s.pairing_busy,
            retry: self.retry_search(),
            bluetooth: label(&subtitle),
            error: label(issue.as_deref().unwrap_or(&s.audio_error)),
            note: label(working.as_deref().unwrap_or(
                if issue.is_some() || self.picker.is_some() {
                    &[]
                } else {
                    &s.note
                },
            )),
            search: label(&search),
            output: label(&output),
            input: label(&input),
            home: grid.home(),
            exit: grid.exit(),
            search_box: grid.search(),
            speaker: grid.audio(false),
            microphone: grid.audio(true),
            devices,
            endpoints,
        };
        sheet.draw_enabled(
            g,
            w,
            h,
            [self.audio_enabled(false), self.audio_enabled(true)],
        )?;
        if matches!(hot, Hit::Control(_, ControlHit::Scroll))
            || self.scroll_grip.is_some_and(|v| v.0 == self.serial)
        {
            if let Some(mut thumb) = grid.scroll_thumb(total, shown, self.offset) {
                thumb.x -= 1.;
                thumb.w += 2.;
                g.pill(&crate::panel_draw::Brush::solid(0xb4c4d8eb)?, thumb)?;
            }
        }
        let mut hot_box = None;
        self.targets(w, |hit, b| {
            if hot == hit {
                hot_box = Some(b)
            }
        });
        if let Some(b) = hot_box {
            let (ink, corner) = match hot {
                Hit::Home => (0x2083ffe0, 13.),
                Hit::Exit | Hit::Control(_, ControlHit::Confirm(_)) => (0x30ff8b89, 10.),
                Hit::Control(_, ControlHit::Audio(_)) => (0x17ffffff, 11.),
                _ => (0x17ffffff, 9.),
            };
            g.round(&crate::panel_draw::Brush::solid(ink)?, b, corner)?;
        }
        Some(())
    }
}
