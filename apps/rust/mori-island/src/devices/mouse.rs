//! Read-only battery providers. The Basilisk query below is restricted to
//! its exact receiver. HID++ uses separate vendor-defined collections.
//! Report layout: https://github.com/openrazer/openrazer (Basilisk X).
use std::{
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Devices::{DeviceAndDriverInstallation::*, HumanInterfaceDevice::*},
    Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE},
    Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING},
    System::{SystemInformation::GetTickCount64, Threading::Sleep},
};
mod lightspeed;
const PREFIX: &str = r"\\?\HID#VID_1532&PID_0083";
const SIZE: usize = 91;
type Report = [u8; SIZE];

#[no_mangle]
pub extern "C" fn mori_island_mouse_checksum(packet: &Report) -> u8 {
    packet[3..89].iter().fold(0, |a, b| a ^ b)
}
#[no_mangle]
pub extern "C" fn mori_island_mouse_query(packet: &mut Report) {
    *packet = [0; SIZE];
    packet[2] = 0xff;
    packet[6..9].copy_from_slice(&[2, 7, 0x80]);
    packet[89] = mori_island_mouse_checksum(packet);
}
#[no_mangle]
pub extern "C" fn mori_island_mouse_parse(reply: &Report) -> i32 {
    if reply[..3] != [0, 2, 0xff]
        || reply[6..9] != [2, 7, 0x80]
        || (reply[89] != 0 && reply[89] != mori_island_mouse_checksum(reply))
    {
        return -1;
    }
    (i32::from(reply[10]) * 100 + 127) / 255
}

struct Device(HANDLE);
impl Drop for Device {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
impl Device {
    fn battery(&self) -> Option<i32> {
        unsafe {
            let mut attr: HIDD_ATTRIBUTES = zeroed();
            attr.Size = size_of::<HIDD_ATTRIBUTES>() as u32;
            if HidD_GetAttributes(self.0, &mut attr) == 0
                || attr.VendorID != 0x1532
                || attr.ProductID != 0x0083
            {
                return None;
            }
            let mut data = 0;
            if HidD_GetPreparsedData(self.0, &mut data) == 0 {
                return None;
            }
            let mut caps: HIDP_CAPS = zeroed();
            let status = HidP_GetCaps(data, &mut caps);
            HidD_FreePreparsedData(data);
            if status != HIDP_STATUS_SUCCESS
                || caps.UsagePage != 1
                || caps.Usage != 2
                || caps.FeatureReportByteLength as usize != SIZE
            {
                return None;
            }
            let mut request = [0; SIZE];
            mori_island_mouse_query(&mut request);
            if HidD_SetFeature(self.0, request.as_ptr().cast(), SIZE as u32) == 0 {
                return None;
            }
            for _ in 0..3 {
                Sleep(5);
                let mut reply = [0; SIZE];
                if HidD_GetFeature(self.0, reply.as_mut_ptr().cast(), SIZE as u32) == 0 {
                    return None;
                }
                if reply[1] != 1 {
                    let value = mori_island_mouse_parse(&reply);
                    return (value >= 0).then_some(value);
                }
            }
        }
        None
    }
}
fn interfaces() -> Option<Vec<u16>> {
    const PRESENT: u32 = CM_GET_DEVICE_INTERFACE_LIST_PRESENT;
    let mut hid = unsafe { zeroed() };
    let mut len = 0;
    unsafe {
        HidD_GetHidGuid(&mut hid);
        if CM_Get_Device_Interface_List_SizeW(&mut len, &hid, null(), PRESENT) != CR_SUCCESS
            || !(1..=1024 * 1024).contains(&len)
        {
            return None;
        }
    }
    let mut paths = vec![0u16; len as usize + 1];
    if unsafe { CM_Get_Device_Interface_ListW(&hid, null(), paths.as_mut_ptr(), len, PRESENT) }
        != CR_SUCCESS
    {
        return None;
    }

    Some(paths)
}

#[derive(Default)]
pub struct Receiver {
    logitech: lightspeed::Cache,
    last: Vec<u16>,
    level: i32,
    next: u64,
}
impl Receiver {
    pub(super) fn append(&mut self, devices: &mut Vec<super::Device>) {
        let Some(paths) = interfaces() else { return };
        if let Some(level) = self.razer(&paths) {
            devices.push(super::Device {
                kind: 3,
                name: "Basilisk X HyperSpeed".encode_utf16().collect(),
                id: "usb:1532-0083".encode_utf16().collect(),
                battery: level,
                connected: true,
                ..Default::default()
            });
        }
        self.logitech.refresh(&paths, devices);
    }
    pub(super) fn poll(&mut self, devices: &mut Vec<super::Device>) -> bool {
        self.logitech.append(devices)
    }
    fn razer(&mut self, paths: &[u16]) -> Option<i32> {
        let mut found = false;
        for path in paths.split(|&c| c == 0).take_while(|p| !p.is_empty()) {
            if !super::profiles::prefix(path, PREFIX) {
                continue;
            }
            found = true;
            if self.last == path && unsafe { GetTickCount64() } < self.next {
                return Some(self.level);
            }
            // The slice is followed by the NUL delimiter in paths. Request zero
            // access, exactly as required for the receiver feature collection.
            let handle = unsafe {
                CreateFileW(
                    path.as_ptr(),
                    0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    null(),
                    OPEN_EXISTING,
                    0,
                    null_mut(),
                )
            };
            if handle == INVALID_HANDLE_VALUE || handle.is_null() {
                continue;
            }
            if let Some(level) = Device(handle).battery() {
                self.last.clear();
                self.last.extend_from_slice(path);
                self.level = level;
                self.next = unsafe { GetTickCount64() }.saturating_add(30000);
                return Some(level);
            }
        }
        if !found {
            self.last.clear();
            self.next = 0;
        }
        None
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hardware_filter_remains_specific_to_the_supported_receiver() {
        let accepts = |value: &str| {
            super::super::profiles::prefix(&value.encode_utf16().collect::<Vec<_>>(), PREFIX)
        };
        assert!(accepts(r"\\?\hid#vid_1532&pid_0083&mi_01"));
        assert!(!accepts(r"\\?\HID#VID_1532&PID_0084&MI_01"));
        assert!(!accepts(r"\\?\HID#VID_0000&PID_0083"));
    }
}
