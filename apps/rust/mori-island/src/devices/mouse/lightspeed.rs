//! HID++ 2.x queries on the vendor interface, never on a mouse or keyboard
//! input stream. The receiver assigns the feature indices; no model table.
//! Protocol references:
//! https://github.com/torvalds/linux/blob/master/drivers/hid/hid-logitech-hidpp.c
//! https://github.com/pwr-Solaar/Solaar/tree/master/lib/logitech_receiver
use super::super::{profiles, Device as Accessory};
use super::{Device, *};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Devices::Properties::*,
    Foundation::{GetLastError, ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE, WAIT_OBJECT_0},
    Storage::FileSystem::{ReadFile, WriteFile, FILE_FLAG_OVERLAPPED},
    System::{
        Threading::{CreateEventW, WaitForMultipleObjects},
        IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
    },
};

const SHORT: usize = 7;
const LONG: usize = 20;
const MOUSE: u8 = 3;
const ROOT: u8 = 0;
type Payload = [u8; 16];
type ReportBuf = [u8; LONG];

// The Windows device container joins short and long interfaces of the
// same physical receiver even when two identical receivers are attached.
fn container(path: &[u16]) -> Option<Vec<u16>> {
    let mut instance = [0u16; 512];
    let mut kind = 0;
    let mut size = size_of::<[u16; 512]>() as u32;
    let mut dev = 0;
    let mut id = windows_sys::core::GUID::from_u128(0);
    let mut text = [0u16; 40];
    unsafe {
        if CM_Get_Device_Interface_PropertyW(
            path.as_ptr(),
            &DEVPKEY_Device_InstanceId,
            &mut kind,
            instance.as_mut_ptr().cast(),
            &mut size,
            0,
        ) != CR_SUCCESS
            || kind != DEVPROP_TYPE_STRING
            || !instance.contains(&0)
            || CM_Locate_DevNodeW(&mut dev, instance.as_ptr(), CM_LOCATE_DEVNODE_NORMAL)
                != CR_SUCCESS
        {
            return None;
        }
        size = size_of::<windows_sys::core::GUID>() as u32;
        if CM_Get_DevNode_PropertyW(
            dev,
            &DEVPKEY_Device_ContainerId,
            &mut kind,
            (&mut id as *mut windows_sys::core::GUID).cast(),
            &mut size,
            0,
        ) != CR_SUCCESS
            || kind != DEVPROP_TYPE_GUID
            || windows_sys::Win32::System::Com::StringFromGUID2(&id, text.as_mut_ptr(), 40) != 39
        {
            return None;
        }
    }
    Some(text[..38].to_vec())
}

struct Channel {
    handle: Device,
    size: usize,
}
impl Channel {
    fn open(path: &[u16]) -> Option<Self> {
        // Logitech publishes HID++ on vendor collections with report IDs
        // 0x10 and 0x11. Screen out unrelated HID collections before I/O.
        unsafe {
            let raw = CreateFileW(
                path.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                null_mut(),
            );
            if raw.is_null() || raw == INVALID_HANDLE_VALUE {
                return None;
            }
            let handle = Device(raw);
            let mut attrs: HIDD_ATTRIBUTES = zeroed();
            attrs.Size = size_of::<HIDD_ATTRIBUTES>() as u32;
            if HidD_GetAttributes(raw, &mut attrs) == 0 || attrs.VendorID != 0x046d {
                return None;
            }
            let mut pp = 0;
            if HidD_GetPreparsedData(raw, &mut pp) == 0 {
                return None;
            }
            let mut caps: HIDP_CAPS = zeroed();
            let status = HidP_GetCaps(pp, &mut caps);
            let size = caps.OutputReportByteLength as usize;
            let report = match size {
                SHORT => 0x10,
                LONG => 0x11,
                _ => 0,
            };
            let mut tmp = [0u8; LONG];
            let ok = status == HIDP_STATUS_SUCCESS
                && matches!(
                    (caps.UsagePage, caps.Usage, size),
                    (0xff00, 1, SHORT) | (0xff00, 2, LONG) | (0xff43, 0x202, LONG)
                )
                && report != 0
                && caps.InputReportByteLength == caps.OutputReportByteLength
                && HidP_InitializeReportForID(
                    HidP_Input,
                    report,
                    pp,
                    tmp.as_mut_ptr(),
                    size as u32,
                ) == HIDP_STATUS_SUCCESS
                && HidP_InitializeReportForID(
                    HidP_Output,
                    report,
                    pp,
                    tmp.as_mut_ptr(),
                    size as u32,
                ) == HIDP_STATUS_SUCCESS;
            HidD_FreePreparsedData(pp);
            ok.then_some(Self { handle, size })
        }
    }
}

// The buffers and OVERLAPPED stay allocated until completion, including
// unplug and timeout. No receiver handles are retained between samples.
struct Io<'a> {
    channel: &'a Channel,
    event: Device,
    op: Box<OVERLAPPED>,
    bytes: Box<ReportBuf>,
    active: bool,
}
impl<'a> Io<'a> {
    fn start(channel: &'a Channel, output: Option<ReportBuf>) -> Option<Self> {
        unsafe {
            let event = CreateEventW(null(), 1, 0, null());
            if event.is_null() {
                return None;
            }
            let mut io = Self {
                channel,
                event: Device(event),
                op: Box::new(zeroed()),
                bytes: Box::new(output.unwrap_or_default()),
                active: false,
            };
            io.op.hEvent = event;
            let h = channel.handle.0;
            let n = channel.size as u32;
            let ok = if output.is_some() {
                WriteFile(h, io.bytes.as_ptr(), n, null_mut(), &mut *io.op)
            } else {
                ReadFile(h, io.bytes.as_mut_ptr(), n, null_mut(), &mut *io.op)
            };
            if ok == 0 && GetLastError() != ERROR_IO_PENDING {
                return None;
            }
            io.active = true;
            Some(io)
        }
    }
    fn finish(&mut self) -> Option<ReportBuf> {
        let mut n = 0;
        if unsafe { GetOverlappedResult(self.channel.handle.0, &*self.op, &mut n, 1) } == 0 {
            return None;
        }
        self.active = false;
        (n as usize == self.channel.size).then_some(*self.bytes)
    }
}
impl Drop for Io<'_> {
    fn drop(&mut self) {
        if self.active {
            unsafe {
                CancelIoEx(self.channel.handle.0, &*self.op);
                GetOverlappedResult(self.channel.handle.0, &*self.op, &mut 0, 1);
            }
        }
    }
}

#[derive(Default)]
struct Pair {
    short: Option<Channel>,
    long: Option<Channel>,
}
struct Session<'a> {
    pair: &'a Pair,
    deadline: Instant,
    sw: u8,
    slot: u8,
    long: bool,
}
impl Session<'_> {
    fn wait(&self, events: &[HANDLE], duration: u32) -> Option<usize> {
        let ms = self
            .deadline
            .saturating_duration_since(Instant::now())
            .as_millis()
            .min(duration as u128) as u32;
        let i = unsafe { WaitForMultipleObjects(events.len() as u32, events.as_ptr(), 0, ms) }
            .wrapping_sub(WAIT_OBJECT_0) as usize;
        (i < events.len()).then_some(i)
    }
    fn get(&mut self, feature: u8, function: u8, args: [u8; 3]) -> Option<Payload> {
        if Instant::now() >= self.deadline {
            return None;
        }
        let tx = if self.long {
            self.pair.long.as_ref()
        } else {
            self.pair.short.as_ref()
        }?;
        let mut packet = [0u8; LONG];
        self.sw = 8 + (self.sw + 1) % 8;
        packet[..7].copy_from_slice(&[
            if tx.size == SHORT { 0x10 } else { 0x11 },
            self.slot,
            feature,
            function | self.sw,
            args[0],
            args[1],
            args[2],
        ]);
        self.exchange(
            tx,
            packet,
            if function == 0x10 && feature == ROOT {
                550
            } else {
                160
            },
        )
    }
    fn exchange(&self, tx: &Channel, packet: ReportBuf, timeout: u32) -> Option<Payload> {
        if Instant::now() >= self.deadline {
            return None;
        }
        let mut rx = [self.pair.short.as_ref(), self.pair.long.as_ref()]
            .into_iter()
            .flatten()
            .filter_map(|c| Io::start(c, None))
            .collect::<Vec<_>>();
        if rx.is_empty() {
            return None;
        }
        let mut send = Io::start(tx, Some(packet))?;
        self.wait(&[send.event.0], 75)?;
        send.finish()?;
        for _ in 0..6 {
            let events = [rx[0].event.0, rx.last()?.event.0];
            let index = self.wait(&events[..rx.len()], timeout)?;
            let reply = rx[index].finish()?;
            if matches!(reply[0], 0x10 | 0x11) && reply[1..4] == packet[1..4] {
                return reply[4..].try_into().ok();
            }
            if reply[1] == self.slot
                && matches!(reply[2], 0x8f | 0xff)
                && reply[3..5] == packet[2..4]
            {
                return None;
            }
            rx[index] = Io::start(rx[index].channel, None)?;
        }
        None
    }
    fn lookup(&mut self, id: u16) -> Option<u8> {
        let [hi, lo] = id.to_be_bytes();
        let index = self.get(ROOT, 0, [hi, lo, 0])?[0];
        (1..0x80).contains(&index).then_some(index)
    }
    fn name(&mut self, feature: u8) -> Option<String> {
        let length = self.get(feature, 0, [0; 3])?[0] as usize;
        if !(1..=96).contains(&length) {
            return None;
        }
        let mut bytes = Vec::with_capacity(length);
        while bytes.len() < length {
            let fragment = self.get(feature, 0x10, [bytes.len() as u8, 0, 0])?;
            let part = fragment.len().min(length - bytes.len());
            if fragment[..part].contains(&0) {
                return None;
            }
            bytes.extend_from_slice(&fragment[..part]);
        }
        String::from_utf8(bytes)
            .ok()
            .filter(|s| !s.trim().is_empty() && !s.chars().any(char::is_control))
    }
    fn read(&mut self) -> Option<(Vec<u16>, i32, u32)> {
        let marker = 0x6b;
        let ping = self.get(ROOT, 0x10, [0, 0, marker])?;
        if ping[0] < 2 || ping[2] != marker {
            return None;
        }
        // Device name is optional. Older firmware can report charge but
        // omit a name or type. A failed name lookup must not hide charge.
        let name_index = self.lookup(0x0005);
        let kind = name_index
            .and_then(|n| self.get(n, 0x20, [0; 3]))
            .map(|v| v[0]);
        let level = if let Some(unified) = self.lookup(0x1004) {
            let capabilities = self.get(unified, 0, [0; 3])?;
            let state = self.get(unified, 0x10, [0; 3])?;
            percentage(true, capabilities[1], state[0])?
        } else {
            let status = self.lookup(0x1000)?;
            let state = self.get(status, 0, [0; 3])?;
            percentage(false, 0, state[0])?
        };
        let name = name_index.and_then(|n| self.name(n)).unwrap_or_default();
        Some((
            name.encode_utf16().collect(),
            level,
            if kind == Some(MOUSE) { 3 } else { 4 },
        ))
    }
    fn paired_kind(&self, slot: u8) -> u32 {
        let Some(port) = self.pair.short.as_ref() else {
            return 4;
        };
        let mut packet = [0u8; LONG];
        packet[..5].copy_from_slice(&[0x10, 0xff, 0x83, 0xb5, 0x20 + slot - 1]);
        match self.exchange(port, packet, 90) {
            Some(info) if info[0] == packet[4] && info[7] & 15 == 2 => 3,
            _ => 4,
        }
    }
    fn paired_name(&self, slot: u8) -> Option<Vec<u16>> {
        let port = self.pair.short.as_ref()?;
        let mut packet = [0u8; LONG];
        // Read the model name from the receiver, never pairing credentials.
        packet[..5].copy_from_slice(&[0x10, 0xff, 0x83, 0xb5, 0x40 + slot - 1]);
        let data = self.exchange(port, packet, 80)?;
        if data[0] != packet[4] || !(1..=14).contains(&data[1]) {
            return None;
        }
        let name = std::str::from_utf8(&data[2..2 + data[1] as usize]).ok()?;
        (!name.trim().is_empty() && !name.chars().any(char::is_control))
            .then(|| name.encode_utf16().collect())
    }
}

fn percentage(unified: bool, capabilities: u8, charge: u8) -> Option<i32> {
    // A level mask (critical/low/good/full) is not a percentage.
    if charge > 100
        || if unified {
            capabilities & 2 == 0
        } else {
            charge == 0
        }
    {
        return None;
    }
    Some(i32::from(charge))
}

fn query(paths: &[Vec<u16>], native: &[Vec<u16>]) -> Vec<Accessory> {
    let mut groups = BTreeMap::<Vec<u16>, Pair>::new();
    for path in paths {
        let path = path.iter().copied().chain([0]).collect::<Vec<_>>();
        let Some(id) = container(&path) else { continue };
        if native.contains(&id) {
            continue;
        }
        let Some(port) = Channel::open(&path) else {
            continue;
        };
        let pair = groups.entry(id).or_default();
        if port.size == LONG {
            pair.long = Some(port)
        } else {
            pair.short = Some(port)
        }
    }
    let mut values = Vec::new();
    for (id, pair) in groups {
        let deadline = Instant::now() + Duration::from_millis(1600);
        let receiver = Session {
            pair: &pair,
            deadline,
            slot: 0xff,
            sw: 8,
            long: false,
        };
        for slot in 1..=6 {
            let label = receiver.paired_name(slot);
            if slot > 1 && label.is_none() {
                continue;
            }
            let mut session = Session {
                pair: &pair,
                deadline,
                sw: 8,
                slot,
                long: pair.short.is_none(),
            };
            let value = session.read().or_else(|| {
                if session.long || pair.long.is_none() {
                    return None;
                }
                session.long = true;
                session.read()
            });
            let live = value.is_some();
            let (name, battery, kind) = value.unwrap_or_default();
            let Some(name) = (!name.is_empty())
                .then_some(name)
                .or(label)
                .or_else(|| live.then(|| "Logitech".encode_utf16().collect()))
            else {
                continue;
            };
            let mut identity = id.clone();
            identity.extend(format!("/{slot}").encode_utf16());
            values.push(Accessory {
                id: identity,
                name,
                battery: if live { battery } else { -1 },
                kind: if live {
                    kind
                } else {
                    receiver.paired_kind(slot)
                },
                connected: live,
                ..Default::default()
            });
        }
    }
    values
}

// A sleeping mouse may take several hundred milliseconds to answer. Keep
// receiver I/O off both the UI and the Bluetooth/audio work queue.
#[derive(Default)]
pub(super) struct Cache {
    paths: Vec<Vec<u16>>,
    values: Vec<Accessory>,
    pending: Option<std::sync::mpsc::Receiver<Vec<Accessory>>>,
    next: u64,
}

fn candidates(paths: &[u16]) -> impl Iterator<Item = &[u16]> + Clone {
    paths
        .split(|&c| c == 0)
        .filter(|p| profiles::prefix(p, r"\\?\HID#VID_046D&PID_"))
}
impl Cache {
    pub(super) fn refresh(&mut self, paths: &[u16], devices: &[Accessory]) {
        let matches = candidates(paths);
        let now = unsafe { GetTickCount64() };
        if !matches.clone().eq(self.paths.iter().map(Vec::as_slice)) {
            self.paths = matches.map(<[u16]>::to_vec).collect();
            self.values.clear();
            self.pending = None;
            self.next = 0;
        }
        if now >= self.next && self.pending.is_some() {
            self.pending = None;
        }
        if self.paths.is_empty() || now < self.next || self.pending.is_some() {
            return;
        }
        self.next = now + 5000;
        let ports = self.paths.clone();
        let native = devices
            .iter()
            .filter(|d| d.battery >= 0)
            .map(|d| d.id.clone())
            .collect::<Vec<_>>();
        let (tx, rx) = std::sync::mpsc::channel();
        if std::thread::Builder::new()
            .name("mori-hidpp-battery".into())
            .spawn(move || {
                let _ = tx.send(query(&ports, &native));
            })
            .is_ok()
        {
            self.pending = Some(rx);
        }
    }
    pub(super) fn append(&mut self, devices: &mut Vec<Accessory>) -> bool {
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(values) => {
                    if values.iter().all(|d| d.battery >= 0) {
                        // Set expiry from the sampling time. A result that arrived
                        // while hidden should not get a fresh 30s on reopen.
                        self.next = self.next.saturating_add(25000);
                    }
                    self.values = values;
                    self.pending = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(_) => self.pending = None,
            }
        }
        for row in &self.values {
            if !devices
                .iter()
                .any(|d| !d.id.is_empty() && d.battery >= 0 && row.id.starts_with(&d.id))
            {
                devices.push(row.clone())
            }
        }
        self.pending.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reports_are_percentages_only() {
        assert_eq!(percentage(true, 3, 82), Some(82));
        assert_eq!(percentage(true, 2, 0), Some(0));
        assert_eq!(percentage(true, 1, 0), None);
        assert_eq!(percentage(false, 0, 255), None);
        assert_eq!(percentage(false, 0, 0), None);
    }
    #[test]
    #[ignore = "requires an attached Logitech HID++ peripheral"]
    fn read_connected_receiver_battery() {
        let paths = interfaces().unwrap();
        let mut cache = Cache::default();
        cache.refresh(&paths, &[]);
        let mut output = vec![];
        let stop = Instant::now() + Duration::from_secs(4);
        while cache.append(&mut output) {
            assert!(Instant::now() < stop);
            std::thread::sleep(Duration::from_millis(40));
            output.clear();
        }
        for row in &output {
            println!(
                "device={} battery={:?} type={}",
                String::from_utf16_lossy(&row.name),
                (row.battery >= 0).then_some(row.battery),
                row.kind
            );
        }
        assert!(
            !output.is_empty(),
            "receiver supplied neither a model nor a verified percentage"
        );
    }
}
