//! Owned status data. Borrowed views are emitted in one synchronous read,
//! never retained by the sampler after the host releases its snapshot.
use super::{
    endpoints::{self, Endpoint},
    Device, Text,
};
use std::ffi::c_void;

// A stopped watcher is not proof that Windows completed pairing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SearchEnd {
    Paired,
    Interrupted,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Status {
    pub bluetooth: u32,
    pub radio_ready: bool,
    pub devices: Vec<Device>,
    pub speakers: Vec<Endpoint>,
    pub microphones: Vec<Endpoint>,
    pub audio_ready: bool,
    pub audio_receipts: [Option<(u64, bool)>; 2],
    pub audio_error: Vec<u16>,
    pub note: Vec<u16>,
    pub pairing_busy: bool,
    pub verify_pin: Option<u64>,
    pub scanning: bool,
    pub search_end: Option<SearchEnd>,
}
impl Default for Status {
    fn default() -> Self {
        Self {
            bluetooth: 0,
            radio_ready: false,
            devices: Vec::new(),
            speakers: Vec::new(),
            microphones: Vec::new(),
            audio_ready: false,
            audio_receipts: [None; 2],
            audio_error: Vec::new(),
            note: Vec::new(),
            pairing_busy: false,
            verify_pin: None,
            scanning: false,
            search_end: None,
        }
    }
}
impl Status {
    pub fn audio(&mut self, requests: &[Option<Vec<u16>>; 2], ids: [u64; 2]) {
        self.audio_ready = true;
        let mut failures = 3;
        if let Some((speakers, microphones, failed)) = endpoints::refresh(requests) {
            failures = failed;
            self.speakers = speakers;
            self.microphones = microphones;
            self.audio_error.clear();
            if failed != 0 {
                let message = match failed {
                    1 => "未能切换声音输出",
                    2 => "未能切换麦克风",
                    _ => "未能切换音频设备",
                };
                self.audio_error.extend(message.encode_utf16());
            }
        } else {
            self.audio_error = "无法读取系统声音设备".encode_utf16().collect();
            self.speakers.clear();
            self.microphones.clear();
        }
        self.confirm_audio(requests, ids, failures);
    }
    pub(super) fn confirm_audio(
        &mut self,
        requests: &[Option<Vec<u16>>; 2],
        ids: [u64; 2],
        failures: u8,
    ) {
        for (slot, wanted) in requests.iter().enumerate() {
            if let Some(id) = wanted {
                let rows = if slot == 1 {
                    &self.microphones
                } else {
                    &self.speakers
                };
                let selected = failures & (1 << slot) == 0
                    && rows.iter().any(|row| row.id == *id && row.selected);
                self.audio_receipts[slot] = Some((ids[slot], selected));
            }
        }
    }
    // Pending is presentation state only. Never infer success, battery,
    // pairing or disconnection from acceptance of a Windows request.
    pub(super) fn pending_device(&mut self, target: &Device, mode: u32) {
        use super::job::{DISCONNECT, PAIR, REMOVE};
        let action = match mode {
            0 => 1,
            DISCONNECT => 2,
            PAIR => 6,
            REMOVE => 7,
            _ => return,
        };
        let same =
            |d: &Device| d.id == target.id && d.classic == target.classic && d.le == target.le;
        if mode == PAIR || mode == REMOVE {
            self.search_end = None;
            self.verify_pin = None;
            self.pairing_busy = true;
            if mode == REMOVE {
                self.scanning = false;
            }
            self.note = if mode == PAIR {
                "如有提示，请在 Windows 中确认"
            } else {
                "正在解除配对…"
            }
            .encode_utf16()
            .collect();
        }
        if let Some(row) = self.devices.iter_mut().find(|d| same(d)) {
            row.action = action;
        } else if mode == PAIR {
            // A refreshed snapshot can omit the selected endpoint while
            // Windows is waiting for the user to confirm pairing.
            let mut row = target.clone();
            row.action = action;
            self.devices.push(row);
        }
    }
    pub(super) fn connecting_after_pair(&mut self, target: &Device) {
        if let Some(row) = self
            .devices
            .iter_mut()
            .find(|d| d.action == 6 && d.id == target.id)
        {
            row.action = 8;
            self.note = "已配对，正在连接…".encode_utf16().collect();
        }
    }
    pub fn has_endpoint(&self, input: bool, id: &[u16]) -> bool {
        let rows = if input {
            &self.microphones
        } else {
            &self.speakers
        };
        !id.is_empty() && rows.iter().any(|row| row.id == id)
    }
    pub fn target(&self, wanted: &Target, change: u32) -> Option<&Device> {
        if self.bluetooth != 1 || wanted.id.units().is_empty() {
            return None;
        }
        self.devices.iter().find(|row| {
            row.id == wanted.id.units()
                && row.classic == wanted.classic
                && row.le == wanted.le
                && (change < 2 || row.name == wanted.name.units())
                && row.command(change)
        })
    }
    pub unsafe fn emit(&self, sink: &Sink) -> bool {
        let header = Header {
            reserved: [-1; 5],
            bluetooth: self.bluetooth,
            error: Text::view(&self.audio_error),
            note: Text::view(&self.note),
            ready: self.audio_ready,
            busy: self.pairing_busy,
            scanning: self.scanning,
        };
        if !unsafe { (sink.header)(sink.context, &header) } {
            return false;
        }
        for d in &self.devices {
            let row = Row {
                identity: Target::from(d),
                kind: d.kind,
                action: d.action,
                battery: d.battery,
                connected: d.connected,
                paired: d.paired,
                ready: d.input_ready,
                nearby: d.nearby,
            };
            if !unsafe { (sink.row)(sink.context, &row) } {
                return false;
            }
        }
        for (input, rows) in [(false, &self.speakers), (true, &self.microphones)] {
            for item in rows {
                if !unsafe {
                    (sink.endpoint)(
                        sink.context,
                        Text::view(&item.id),
                        Text::view(&item.name),
                        input,
                        item.selected,
                        item.secondary,
                    )
                } {
                    return false;
                }
            }
        }
        true
    }
}

#[repr(C)]
pub struct Header {
    // Preserve offsets for existing consumers of the device snapshot.
    reserved: [i32; 5],
    bluetooth: u32,
    error: Text,
    note: Text,
    ready: bool,
    busy: bool,
    scanning: bool,
}
#[repr(C)]
pub struct Target {
    id: Text,
    name: Text,
    classic: u64,
    le: u64,
}
impl From<&Device> for Target {
    fn from(d: &Device) -> Self {
        Self {
            id: Text::view(&d.id),
            name: Text::view(&d.name),
            classic: d.classic,
            le: d.le,
        }
    }
}
#[repr(C)]
pub struct Row {
    identity: Target,
    kind: u32,
    action: u32,
    battery: i32,
    connected: bool,
    paired: bool,
    ready: bool,
    nearby: bool,
}
#[repr(C)]
pub struct Sink {
    context: *mut c_void,
    header: unsafe extern "C" fn(*mut c_void, &Header) -> bool,
    row: unsafe extern "C" fn(*mut c_void, &Row) -> bool,
    endpoint: unsafe extern "C" fn(*mut c_void, Text, Text, bool, bool, bool) -> bool,
}
const _: () = {
    assert!(std::mem::size_of::<Header>() == 64 && std::mem::offset_of!(Header, error) == 24);
    assert!(std::mem::size_of::<Target>() == 48);
    assert!(std::mem::size_of::<Row>() == 64 && std::mem::offset_of!(Row, connected) == 60);
    assert!(std::mem::size_of::<Sink>() == 32);
};

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn devices_that_change_under_the_pointer_cannot_receive_an_old_command() {
        let mut value = Status {
            bluetooth: 1,
            ..Status::default()
        };
        let mut device = Device {
            id: vec![41],
            name: vec![56],
            paired: true,
            connected: true,
            classic: 80,
            kind: 1,
            ..Default::default()
        };
        value.devices.push(device.clone());
        assert!(value.target(&Target::from(&device), 1).is_some());
        assert!(value.target(&Target::from(&device), 0).is_none());
        device.classic = 81;
        assert!(value.target(&Target::from(&device), 1).is_none());
        device.classic = 80;
        device.name = vec![57];
        assert!(value.target(&Target::from(&device), 3).is_none());
        value.bluetooth = 2;
        assert!(value.target(&Target::from(&device), 1).is_none());
    }
}
