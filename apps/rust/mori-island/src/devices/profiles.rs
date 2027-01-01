//! Cached Bluetooth inventory. Join by the Windows container GUID. Presence
//! alone is not a live connection and this path never issues an inquiry.
use std::{
    collections::BTreeMap,
    ffi::c_void,
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
    slice,
};
use windows::core::PCWSTR;
use windows_sys::{
    core::GUID,
    Win32::{
        Devices::{Bluetooth::*, DeviceQuery::*, Properties::*},
        Foundation::FILETIME,
        System::{Com::StringFromGUID2, SystemInformation::GetSystemTimeAsFileTime},
    },
};

const BATTERY: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID::from_u128(0x104ea319_6ee2_4701_bd47_8ddbf425bbe5),
    pid: 2,
};
const STAMP: DEVPROPKEY = DEVPROPKEY {
    fmtid: BATTERY.fmtid,
    pid: 3,
};
const SYSTEM_BATTERY: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID::from_u128(0x49cd1f76_5626_4b17_a48e_aa1a0a221310),
    pid: 10,
};
type Key = [u16; 38];

fn key(property: DEVPROPKEY) -> DEVPROPCOMPKEY {
    DEVPROPCOMPKEY {
        Key: property,
        Store: DEVPROP_STORE_SYSTEM,
        LocaleName: null(),
    }
}
fn guid_eq(a: &GUID, b: &GUID) -> bool {
    a.data1 == b.data1 && a.data2 == b.data2 && a.data3 == b.data3 && a.data4 == b.data4
}
pub(super) fn upper(ch: u16) -> u16 {
    if (97..=122).contains(&ch) {
        ch - 32
    } else {
        ch
    }
}
pub(super) fn prefix(text: &[u16], s: &str) -> bool {
    text.len() >= s.len()
        && text[..s.len()]
            .iter()
            .copied()
            .map(upper)
            .eq(s.encode_utf16())
}
fn address(value: &[u16]) -> u64 {
    if value.len() < 12 || value.get(12).is_some_and(|v| *v != 92) {
        return 0;
    }
    value[..12]
        .iter()
        .try_fold(0u64, |n, c| {
            Some((n << 4) | char::from_u32(*c as u32)?.to_digit(16)? as u64)
        })
        .unwrap_or(0)
}
/// # Safety
/// The argument must be null or point to a terminated UTF-16 device path.
#[no_mangle]
pub unsafe extern "C" fn mori_island_bt_address(raw: *const u16) -> u64 {
    if raw.is_null() {
        return 0;
    }
    address(unsafe { PCWSTR(raw).as_wide() })
}

struct Objects {
    items: *mut DEV_OBJECT,
    count: u32,
}
impl Drop for Objects {
    fn drop(&mut self) {
        if !self.items.is_null() {
            unsafe {
                DevFreeObjects(self.count, self.items);
            }
        }
    }
}
impl Objects {
    fn load(
        class: DEV_OBJECT_TYPE,
        wanted: &[DEVPROPCOMPKEY],
        prefix: Option<&str>,
    ) -> Option<Self> {
        let mut value: Vec<u16> = prefix
            .unwrap_or_default()
            .encode_utf16()
            .chain([0])
            .collect();
        let query = DEVPROP_FILTER_EXPRESSION {
            Operator: DEVPROP_OPERATOR_BEGINS_WITH_IGNORE_CASE,
            Property: DEVPROPERTY {
                CompKey: key(DEVPKEY_Device_InstanceId),
                Type: DEVPROP_TYPE_STRING,
                BufferSize: (value.len() * 2) as u32,
                Buffer: value.as_mut_ptr().cast(),
            },
        };
        let mut list = Self {
            items: null_mut(),
            count: 0,
        };
        let filter = if prefix.is_some() { &query } else { null() };
        let status = unsafe {
            DevGetObjects(
                class,
                DevQueryFlagNone as u32,
                wanted.len() as u32,
                wanted.as_ptr(),
                u32::from(prefix.is_some()),
                filter,
                &mut list.count,
                &mut list.items,
            )
        };
        (status >= 0).then_some(list)
    }
    fn rows(&self) -> &[DEV_OBJECT] {
        if self.items.is_null() {
            &[]
        } else {
            unsafe { slice::from_raw_parts(self.items, self.count as usize) }
        }
    }
}

/// DEV_OBJECT and all referenced properties belong to DevGetObjects until
/// the corresponding Objects guard is dropped.
struct Node<'a>(&'a DEV_OBJECT);
impl Node<'_> {
    fn path(&self) -> Option<&[u16]> {
        let ptr = self.0.pszObjectId;
        if ptr.is_null() {
            return None;
        }
        Some(unsafe { slice::from_raw_parts(ptr, PCWSTR(ptr).len()) })
    }
    fn property(&self, key: &DEVPROPKEY, kind: DEVPROPTYPE) -> Option<&DEVPROPERTY> {
        if self.0.pProperties.is_null() {
            return None;
        }
        let fields =
            unsafe { slice::from_raw_parts(self.0.pProperties, self.0.cPropertyCount as usize) };
        fields.iter().find(|p| {
            p.Type == kind
                && !p.Buffer.is_null()
                && p.CompKey.Key.pid == key.pid
                && guid_eq(&p.CompKey.Key.fmtid, &key.fmtid)
        })
    }
    // Only used with POD values of the matching property type; DevQuery
    // properties need not have native alignment.
    fn value<T: Copy>(&self, key: &DEVPROPKEY, kind: DEVPROPTYPE) -> Option<T> {
        let p = self.property(key, kind)?;
        if p.BufferSize as usize != size_of::<T>() {
            return None;
        }
        Some(unsafe { p.Buffer.cast::<T>().read_unaligned() })
    }
    fn flag(&self, key: &DEVPROPKEY) -> bool {
        self.value::<u8>(key, DEVPROP_TYPE_BOOLEAN).unwrap_or(0) != 0
    }
    fn name(&self, key: &DEVPROPKEY) -> Vec<u16> {
        let Some(p) = self.property(key, DEVPROP_TYPE_STRING) else {
            return Vec::new();
        };
        let source = p.Buffer.cast::<u16>();
        (0..(p.BufferSize as usize / 2).min(128))
            .map(|i| unsafe { source.add(i).read_unaligned() })
            .take_while(|&ch| ch != 0)
            .map(|ch| ch.max(32))
            .collect()
    }
    fn id(&self) -> Option<Key> {
        let id = self.value::<GUID>(&DEVPKEY_Device_ContainerId, DEVPROP_TYPE_GUID)?;
        if guid_eq(&id, &GUID::from_u128(0)) {
            return None;
        }
        let mut buffer = [0u16; 40];
        if unsafe { StringFromGUID2(&id, buffer.as_mut_ptr(), 40) } != 39 {
            return None;
        }
        buffer[..38].try_into().ok()
    }
    fn battery(&self) -> Option<i32> {
        if let Some(stamp) = self
            .value::<u64>(&STAMP, DEVPROP_TYPE_FILETIME)
            .filter(|&v| v != 0)
        {
            let mut time = FILETIME {
                dwLowDateTime: 0,
                dwHighDateTime: 0,
            };
            unsafe {
                GetSystemTimeAsFileTime(&mut time);
            }
            let now = (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
            if now.saturating_sub(stamp) > 12 * 60 * 60 * 10_000_000 {
                return None;
            }
        }
        for key in [&BATTERY, &SYSTEM_BATTERY] {
            if let Some(v) = self
                .value::<u8>(key, DEVPROP_TYPE_BYTE)
                .filter(|v| *v <= 100)
            {
                return Some(i32::from(v));
            }
            if let Some(v) = self
                .value::<u32>(key, DEVPROP_TYPE_UINT32)
                .filter(|v| *v <= 100)
            {
                return Some(v as i32);
            }
        }
        None
    }
}

#[derive(Default)]
struct Accessory {
    name: Vec<u16>,
    battery: Option<i32>,
    classic: u64,
    le: u64,
    kind: u32,
    input_ready: bool,
    connected: bool,
    paired: bool,
}
const GENERIC: u32 = 0;
const AUDIO: u32 = 1;
const INPUT: u32 = 2;
#[derive(Default)]
pub struct Profiles(BTreeMap<Key, Accessory>);
impl Profiles {
    fn add(&mut self, node: Node<'_>) {
        let (Some(path), Some(id)) = (node.path(), node.id()) else {
            return;
        };
        let classic = prefix(path, r"BTHENUM\DEV_");
        let le = prefix(path, r"BTHLE\DEV_");
        let input = prefix(path, r"BTHENUM\{00001124-") || prefix(path, r"BTHLEDEVICE\{00001812-");
        let audio = [
            r"BTHENUM\{0000110B-",
            r"BTHENUM\{0000111E-",
            r"BTHENUM\{00001108-",
            r"BTHHFENUM\",
        ]
        .iter()
        .any(|s| prefix(path, s));
        let hid = prefix(path, r"HID\");
        if hid
            && !self.0.contains_key(&id)
            && (!prefix(path, r"HID\VID_") || !node.flag(&DEVPKEY_Device_IsPresent))
        {
            return;
        }
        let battery = node.battery();
        if !classic && !le && !input && !audio && !hid && battery.is_none() {
            return;
        }
        let item = self.0.entry(id).or_default();
        if classic {
            item.classic = address(&path[12..]);
        }
        if le {
            item.le = address(&path[10..]);
        }
        if audio {
            item.kind = AUDIO;
        }
        if input && item.kind == GENERIC {
            item.kind = INPUT;
        }
        if hid && node.flag(&DEVPKEY_Device_IsPresent) {
            item.input_ready = true;
            if item.kind == GENERIC {
                item.kind = INPUT;
            }
        }
        if (classic || le) && item.name.is_empty() {
            item.name = node.name(&DEVPKEY_Device_FriendlyName);
        }
        if battery.is_some() && (classic || le || item.battery.is_none()) {
            item.battery = battery;
        }
    }
    fn container(&mut self, node: Node<'_>) {
        let Some(path) = node.path() else { return };
        let Ok(mut key) = Key::try_from(path) else {
            return;
        };
        key.iter_mut().for_each(|ch| *ch = upper(*ch));
        let Some(item) = self.0.get_mut(&key) else {
            return;
        };
        if item.name.is_empty() {
            item.name = node.name(&DEVPKEY_DeviceContainer_FriendlyName);
        }
        item.paired = node.flag(&DEVPKEY_DeviceContainer_IsPaired);
        item.connected = node.flag(&DEVPKEY_DeviceContainer_IsConnected);
        if item.battery.is_none() {
            item.battery = node.battery();
        }
    }
    fn collect(&mut self) -> Option<()> {
        self.0.clear();
        let fields = [
            DEVPKEY_Device_ContainerId,
            DEVPKEY_Device_FriendlyName,
            BATTERY,
            STAMP,
            SYSTEM_BATTERY,
            DEVPKEY_Device_IsPresent,
        ]
        .map(key);
        for raw in Objects::load(DevObjectTypeDevice, &fields, Some("BTH"))?.rows() {
            self.add(Node(raw));
        }
        if let Some(hids) = Objects::load(DevObjectTypeDevice, &fields, Some(r"HID\")) {
            for raw in hids.rows() {
                self.add(Node(raw));
            }
        }
        let keys = [
            DEVPKEY_DeviceContainer_FriendlyName,
            DEVPKEY_DeviceContainer_IsConnected,
            DEVPKEY_DeviceContainer_IsPaired,
            BATTERY,
            STAMP,
            SYSTEM_BATTERY,
        ]
        .map(key);
        for raw in Objects::load(DevObjectTypeDeviceContainer, &keys, None)?.rows() {
            self.container(Node(raw));
        }
        if self.0.values().any(|r| r.classic != 0) {
            self.classic();
        }
        self.retain_devices();
        Some(())
    }
    fn retain_devices(&mut self) {
        self.0.retain(|_, row| {
            // Presence alone is insufficient. Only surface a local peripheral
            // if its live HID interface and the Windows battery property agree.
            if row.classic == 0 && row.le == 0 {
                if !row.input_ready || row.battery.is_none() {
                    return false;
                }
                row.kind = 4;
                row.paired = false;
                row.connected = true;
                if row.name.is_empty() {
                    row.name = "无线外设".encode_utf16().collect();
                }
                return true;
            }
            if !row.connected && !row.paired {
                return false;
            }
            if !row.connected {
                row.battery = None;
            }
            if row.name.is_empty() {
                row.name = "蓝牙设备".encode_utf16().collect();
            }
            true
        });
    }
    fn classic(&mut self) {
        let mut search: BLUETOOTH_DEVICE_SEARCH_PARAMS = unsafe { zeroed() };
        search.dwSize = size_of::<BLUETOOTH_DEVICE_SEARCH_PARAMS>() as u32;
        search.fReturnAuthenticated = 1;
        search.fReturnRemembered = 1;
        search.fReturnConnected = 1;
        // fIssueInquiry stays false. Searching nearby is a separate explicit action.
        let mut info: BLUETOOTH_DEVICE_INFO = unsafe { zeroed() };
        info.dwSize = size_of::<BLUETOOTH_DEVICE_INFO>() as u32;
        let handle = unsafe { BluetoothFindFirstDevice(&search, &mut info) };
        if handle.is_null() {
            return;
        }
        loop {
            let id = unsafe { info.Address.Anonymous.ullLong };
            for row in self
                .0
                .values_mut()
                .filter(|row| row.classic != 0 && row.classic == id)
            {
                row.paired |= info.fAuthenticated != 0;
                if row.le == 0 {
                    row.connected = info.fConnected != 0;
                }
                if row.name.is_empty() {
                    row.name
                        .extend(info.szName.iter().copied().take_while(|&c| c != 0));
                }
                if row.kind == GENERIC {
                    row.kind = match (info.ulClassofDevice >> 8) & 31 {
                        4 => AUDIO,
                        5 => INPUT,
                        _ => GENERIC,
                    };
                }
            }
            info.dwSize = size_of::<BLUETOOTH_DEVICE_INFO>() as u32;
            if unsafe { BluetoothFindNextDevice(handle, &mut info) } == 0 {
                break;
            }
        }
        unsafe {
            BluetoothFindDeviceClose(handle);
        }
    }
}

#[repr(C)]
pub struct DeviceView {
    id: *const u16,
    name: *const u16,
    len: usize,
    classic: u64,
    le: u64,
    kind: u32,
    battery: i32,
    input_ready: bool,
    connected: bool,
    paired: bool,
}
const _: () =
    assert!(size_of::<DeviceView>() == 56 && std::mem::offset_of!(DeviceView, input_ready) == 48);
type Emit = unsafe extern "C" fn(*mut c_void, &DeviceView) -> bool;
#[no_mangle]
pub extern "C" fn mori_island_profiles_new() -> *mut Profiles {
    Box::into_raw(Box::default())
}
/// # Safety
/// The profiles are created by mori_island_profiles_new. Close exactly once.
#[no_mangle]
pub unsafe extern "C" fn mori_island_profiles_close(raw: *mut Profiles) {
    if !raw.is_null() {
        drop(unsafe { Box::from_raw(raw) })
    }
}
/// # Safety
/// The DEV_OBJECT and all associated properties must remain live until return.
#[no_mangle]
pub unsafe extern "C" fn mori_island_profiles_add(profiles: &mut Profiles, row: &DEV_OBJECT) {
    profiles.add(Node(row));
}
/// # Safety
/// emit synchronously consumes each borrowed record, retaining no pointers.
#[no_mangle]
pub unsafe extern "C" fn mori_island_profiles_emit(
    profiles: &Profiles,
    ctx: *mut c_void,
    emit: Emit,
) -> bool {
    let mut rows: Vec<_> = profiles.0.iter().collect();
    rows.sort_by(|a, b| {
        b.1.connected
            .cmp(&a.1.connected)
            .then_with(|| a.1.name.cmp(&b.1.name))
    });
    for (id, row) in rows {
        let view = DeviceView {
            id: id.as_ptr(),
            name: row.name.as_ptr(),
            len: row.name.len(),
            classic: row.classic,
            le: row.le,
            kind: row.kind,
            battery: row.battery.unwrap_or(-1),
            input_ready: row.input_ready,
            paired: row.paired,
            connected: row.connected,
        };
        if !unsafe { emit(ctx, &view) } {
            return false;
        }
    }
    true
}

pub(super) fn cached() -> (u32, Vec<super::Device>) {
    let state = super::winrt::mori_island_radio();
    let Some(mut devices) = devices() else {
        return (4, Vec::new());
    };
    if state == 2 {
        devices.retain(|r| r.kind == 4);
    }
    devices.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then_with(|| a.name.cmp(&b.name))
    });
    (
        if devices.iter().any(|d| d.kind != 4) {
            1
        } else {
            state
        },
        devices,
    )
}
pub(super) fn devices() -> Option<Vec<super::Device>> {
    let mut profiles = Profiles::default();
    profiles.collect()?;
    let devices = profiles
        .0
        .into_iter()
        .map(|(id, row)| super::Device {
            id: id.to_vec(),
            name: row.name,
            battery: row.battery.unwrap_or(-1),
            classic: row.classic,
            le: row.le,
            kind: row.kind,
            connected: row.connected,
            paired: row.paired,
            input_ready: row.input_ready,
            ..Default::default()
        })
        .collect::<Vec<_>>();
    Some(devices)
}
#[test]
fn standard_hid_battery_needs_no_vendor_table() {
    let mut p = Profiles::default();
    let mut add = |id, active, battery| {
        p.0.insert(
            [id; 38],
            Accessory {
                input_ready: active,
                battery,
                ..Default::default()
            },
        );
    };
    add(1, true, Some(68));
    add(2, false, Some(84));
    add(3, true, None);
    p.0.insert(
        [4; 38],
        Accessory {
            kind: 2,
            le: 13,
            paired: true,
            battery: Some(52),
            ..Default::default()
        },
    );
    p.retain_devices();
    assert_eq!(p.0.len(), 2);
    let local = &p.0[&[1; 38]];
    assert!(local.connected && !local.paired && local.battery == Some(68));
    assert!(p.0[&[4; 38]].battery.is_none());
}
