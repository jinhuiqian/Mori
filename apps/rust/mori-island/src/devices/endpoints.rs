//! Windows playback and recording endpoints. Keep communications settings
//! separate, and roll back partial changes only while still owning the role.
#![allow(non_snake_case)]
use super::{mori_island_secondary_endpoint, Text};
use std::{collections::BTreeSet, ffi::c_void, mem::size_of, ptr::null_mut};
use windows::{
    core::{interface, IUnknown, IUnknown_Vtbl, GUID, HRESULT, PCWSTR, PROPVARIANT, PWSTR},
    Win32::{
        Media::{Audio::*, KernelStreaming::*},
        System::Com::{CoCreateInstance, CoTaskMemFree, StringFromGUID2, CLSCTX_ALL, STGM_READ},
        UI::Shell::PropertiesSystem::PROPERTYKEY,
    },
};
use windows_sys::Win32::System::Variant::{VT_CLSID, VT_LPWSTR, VT_UI4};

// Windows has no supported Core Audio default setter. Keep the same
// PolicyConfig interface and slot order as the existing desktop host.
const POLICY: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
#[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: IUnknown {
    fn GetMixFormat(&self, id: *const u16, format: *mut *mut c_void) -> HRESULT;
    fn GetDeviceFormat(&self, id: *const u16, mode: i32, format: *mut *mut c_void) -> HRESULT;
    fn ResetDeviceFormat(&self, id: *const u16) -> HRESULT;
    fn SetDeviceFormat(&self, id: *const u16, old: *mut c_void, new: *mut c_void) -> HRESULT;
    fn GetProcessingPeriod(&self, id: *const u16, flags: i32, a: *mut i64, b: *mut i64) -> HRESULT;
    fn SetProcessingPeriod(&self, id: *const u16, value: *mut i64) -> HRESULT;
    fn GetShareMode(&self, id: *const u16, mode: *mut c_void) -> HRESULT;
    fn SetShareMode(&self, id: *const u16, mode: *mut c_void) -> HRESULT;
    fn GetPropertyValue(
        &self,
        id: *const u16,
        fx: i32,
        key: *const PROPERTYKEY,
        v: *mut PROPVARIANT,
    ) -> HRESULT;
    fn SetPropertyValue(
        &self,
        id: *const u16,
        fx: i32,
        key: *const PROPERTYKEY,
        v: *mut PROPVARIANT,
    ) -> HRESULT;
    fn SetDefaultEndpoint(&self, id: *const u16, role: ERole) -> HRESULT;
}

const NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
    pid: 14,
};
const FORM: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x1da5d803_d492_4edd_8c23_e0c0ffee7f0e),
    pid: 0,
};
const CONTAINER: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x8c7ed206_3f8a_4827_b3ab_ae9e1faefc6c),
    pid: 2,
};

fn string(value: &PROPVARIANT) -> Option<Vec<u16>> {
    unsafe {
        let v = &value.as_raw().Anonymous.Anonymous;
        if v.vt != VT_LPWSTR || v.Anonymous.pwszVal.is_null() {
            return None;
        }
        Some(PCWSTR(v.Anonymous.pwszVal).as_wide().to_vec())
    }
}
fn number(value: &PROPVARIANT) -> Option<u32> {
    unsafe {
        let v = &value.as_raw().Anonymous.Anonymous;
        (v.vt == VT_UI4).then(|| v.Anonymous.ulVal)
    }
}

fn container(device: &IMMDevice) -> Option<Vec<u16>> {
    unsafe {
        let store = device.OpenPropertyStore(STGM_READ).ok()?;
        let value = store.GetValue(&CONTAINER).ok()?;
        let v = &value.as_raw().Anonymous.Anonymous;
        if v.vt == VT_CLSID && !v.Anonymous.puuid.is_null() {
            let mut id = [0u16; 40];
            let len = StringFromGUID2(v.Anonymous.puuid.cast(), &mut id);
            if len > 1 {
                return Some(id[..len as usize - 1].to_vec());
            }
        }
        string(&value)
    }
}
fn take(raw: PWSTR) -> Option<Vec<u16>> {
    if raw.is_null() {
        return None;
    }
    unsafe {
        let result = raw.as_wide().to_vec();
        CoTaskMemFree(Some(raw.as_ptr().cast()));
        Some(result)
    }
}
fn current(list: &IMMDeviceEnumerator, flow: EDataFlow, role: ERole) -> Vec<u16> {
    unsafe {
        list.GetDefaultAudioEndpoint(flow, role)
            .and_then(|device| device.GetId())
    }
    .ok()
    .and_then(take)
    .unwrap_or_default()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Endpoint {
    pub id: Vec<u16>,
    pub name: Vec<u16>,
    pub selected: bool,
    pub secondary: bool,
}
impl Endpoint {
    fn folded(&self) -> bool {
        self.secondary && !self.selected
    }
}
fn active(list: &IMMDeviceEnumerator, flow: EDataFlow) -> Vec<Endpoint> {
    let Ok(devices) = (unsafe { list.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE) }) else {
        return Vec::new();
    };
    let current = current(list, flow, eConsole);
    let mut rows = Vec::new();
    for i in 0..unsafe { devices.GetCount() }.unwrap_or(0) {
        let Ok(device) = (unsafe { devices.Item(i) }) else {
            continue;
        };
        let Ok(store) = (unsafe { device.OpenPropertyStore(STGM_READ) }) else {
            continue;
        };
        let Some(id) = unsafe { device.GetId() }
            .ok()
            .and_then(take)
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        let Some(name) = unsafe { store.GetValue(&NAME) }
            .ok()
            .and_then(|v| string(&v))
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let form = unsafe { store.GetValue(&FORM) }
            .ok()
            .and_then(|v| number(&v))
            .unwrap_or(UnknownFormFactor.0 as u32);
        let secondary = unsafe {
            mori_island_secondary_endpoint(
                name.as_ptr(),
                name.len(),
                flow == eCapture,
                form == RemoteNetworkDevice.0 as u32,
                form == DigitalAudioDisplayDevice.0 as u32,
            )
        };
        rows.push(Endpoint {
            selected: id == current,
            id,
            name,
            secondary,
        });
    }
    rows.sort_by(|a, b| {
        a.folded()
            .cmp(&b.folded())
            .then_with(|| b.selected.cmp(&a.selected))
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.id.cmp(&b.id))
    });
    rows
}

fn switch(
    target: &[u16],
    get: impl Fn(ERole) -> Vec<u16>,
    set: impl Fn(ERole, &[u16]) -> bool,
) -> bool {
    let roles = [eConsole, eMultimedia];
    let previous = roles.map(&get);
    let changed = roles
        .iter()
        .zip(&previous)
        .all(|(&role, id)| id == target || set(role, target));
    if changed && roles.into_iter().all(|role| get(role) == target) {
        return true;
    }
    for (role, id) in roles.into_iter().zip(&previous) {
        if !id.is_empty() && id != target && get(role) == target {
            set(role, id);
        }
    }
    false
}
fn change(list: &IMMDeviceEnumerator, flow: EDataFlow, target: &[u16]) -> bool {
    if !active(list, flow).iter().any(|d| d.id == target) {
        return false;
    }
    let Ok(policy) = (unsafe { CoCreateInstance::<_, IPolicyConfig>(&POLICY, None, CLSCTX_ALL) })
    else {
        return false;
    };
    switch(
        target,
        |role| current(list, flow, role),
        |role, id| {
            let mut w = id.to_vec();
            w.push(0);
            unsafe { policy.SetDefaultEndpoint(w.as_ptr(), role) }.is_ok()
        },
    )
}
// Strip a redundant endpoint role only when doing so cannot collapse
// different outputs. Number exact duplicates by endpoint id, not list order.
pub(super) fn display_names(rows: &mut [Endpoint]) {
    let names = rows
        .iter()
        .map(|r| String::from_utf16_lossy(&r.name).replace(['\n', '\r'], " "))
        .collect::<Vec<_>>();
    let short = names
        .iter()
        .map(|name| {
            name.split_once(" (")
                .and_then(|(role, tail)| {
                    let inner = tail.strip_suffix(')')?;
                    (!inner.is_empty()
                        && matches!(
                            role,
                            "扬声器"
                                | "麦克风"
                                | "麦克风阵列"
                                | "耳机"
                                | "Speakers"
                                | "Microphone"
                                | "Headphones"
                                | "Microphone Array"
                        ))
                    .then_some(inner)
                })
                .unwrap_or(name)
        })
        .collect::<Vec<_>>();
    for i in 0..rows.len() {
        let mut position = 1;
        let mut duplicate = false;
        let mut retain_role = false;
        for j in 0..rows.len() {
            if i == j || short[i] != short[j] {
                continue;
            }
            if names[i] != names[j] {
                retain_role = true;
            } else {
                duplicate = true;
                position += usize::from(rows[j].id < rows[i].id);
            }
        }
        let value = if retain_role {
            names[i].as_str()
        } else {
            short[i]
        };
        rows[i].name = if duplicate {
            format!("{position} · {value}").encode_utf16().collect()
        } else {
            value.encode_utf16().collect()
        };
    }
}

pub(super) fn refresh(
    requests: &[Option<Vec<u16>>; 2],
) -> Option<(Vec<Endpoint>, Vec<Endpoint>, u8)> {
    let list = unsafe {
        CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
    }
    .ok()?;
    // Coalesce changes for one direction without discarding a change to
    // the other. Each endpoint is verified again against its own live flow.
    let mut failed = 0;
    for (slot, flow) in [eRender, eCapture].into_iter().enumerate() {
        if requests[slot]
            .as_deref()
            .is_some_and(|id| !change(&list, flow, id))
        {
            failed |= 1 << slot;
        }
    }
    let mut outputs = active(&list, eRender);
    let mut inputs = active(&list, eCapture);
    display_names(&mut outputs);
    display_names(&mut inputs);
    Some((outputs, inputs, failed))
}

fn same(id: &[u16], other: &[u16]) -> bool {
    id.len() == other.len()
        && id
            .iter()
            .zip(other)
            .all(|(&a, &b)| super::profiles::upper(a) == super::profiles::upper(b))
}
fn matches(id: &[u16], address: u64, endpoint: &[u16], filter: &[u16], path: &[u16]) -> bool {
    if id.is_empty() || address == 0 || address >> 48 != 0 {
        return false;
    }
    if same(id, endpoint) || same(id, filter) {
        return true;
    }
    if !["BTHENUM#", "BTHHFENUM#"].iter().any(|s| {
        path.windows(s.len())
            .any(|v| v.iter().copied().eq(s.encode_utf16()))
    }) {
        return false;
    }
    let hex = |ch: u16| ch <= 127 && (ch as u8).is_ascii_hexdigit();
    let token = format!("{address:012X}");
    let Some(i) = path
        .windows(12)
        .position(|v| v.iter().copied().eq(token.encode_utf16()))
    else {
        return false;
    };
    (i == 0 || !hex(path[i - 1])) && (i + 12 == path.len() || !hex(path[i + 12]))
}
/// # Safety
/// All labels are borrowed physical device identifiers for this call.
#[no_mangle]
pub unsafe extern "C" fn mori_island_bt_endpoint(
    id: Text,
    address: u64,
    endpoint: Text,
    filter: Text,
    path: Text,
) -> bool {
    matches(
        id.units(),
        address,
        endpoint.units(),
        filter.units(),
        path.units(),
    )
}

// Only the user-selected physical adapter is addressed. Acceptance means
// the one-shot request was dispatched, never that the link is already up.
pub(super) fn request(id: &[u16], address: u64, disconnect: bool) -> bool {
    visit_audio(id, address, Some(disconnect))
}

// A transient ACL/GATT connection during setup does not make a headset
// usable. Inspect active audio endpoints without issuing a driver command.
pub(super) fn ready(id: &[u16], address: u64) -> bool {
    visit_audio(id, address, None)
}

fn visit_audio(id: &[u16], address: u64, change: Option<bool>) -> bool {
    let Ok(list) = (unsafe {
        CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
    }) else {
        return false;
    };
    let mut seen = BTreeSet::new();
    let mut sent = false;
    for flow in [eRender, eCapture] {
        let flags = if change.is_some() {
            DEVICE_STATE(DEVICE_STATE_UNPLUGGED.0 | DEVICE_STATE_NOTPRESENT.0 | DEVICE_STATE_ACTIVE.0)
        } else {
            DEVICE_STATE_ACTIVE
        };
        let Ok(devices) = (unsafe { list.EnumAudioEndpoints(flow, flags) }) else {
            continue;
        };
        for i in 0..unsafe { devices.GetCount() }.unwrap_or(0) {
            let Ok(item) = (unsafe { devices.Item(i) }) else {
                continue;
            };
            if change.is_none() && !id.is_empty() && container(&item).is_some_and(|v| same(&v, id)) {
                return true;
            }
            let Ok(topology) = (unsafe { item.Activate::<IDeviceTopology>(CLSCTX_ALL, None) })
            else {
                continue;
            };
            for j in 0..unsafe { topology.GetConnectorCount() }.unwrap_or(0) {
                let Some(mut path) = unsafe {
                    topology
                        .GetConnector(j)
                        .and_then(|c| c.GetDeviceIdConnectedTo())
                }
                .ok()
                .and_then(take) else {
                    continue;
                };
                if !seen.insert(path.clone()) {
                    continue;
                }
                path.push(0);
                let Ok(filter) = (unsafe { list.GetDevice(PCWSTR(path.as_ptr())) }) else {
                    continue;
                };
                path.pop();
                path.iter_mut()
                    .for_each(|c| *c = super::profiles::upper(*c));
                if !matches(
                    id,
                    address,
                    &container(&item).unwrap_or_default(),
                    &container(&filter).unwrap_or_default(),
                    &path,
                ) {
                    continue;
                }
                let Some(disconnect) = change else { return true };
                let Ok(control) = (unsafe { filter.Activate::<IKsControl>(CLSCTX_ALL, None) })
                else {
                    continue;
                };
                let command = if disconnect {
                    KSPROPERTY_ONESHOT_DISCONNECT
                } else {
                    KSPROPERTY_ONESHOT_RECONNECT
                };
                let property = KSIDENTIFIER {
                    Anonymous: KSIDENTIFIER_0 {
                        Anonymous: KSIDENTIFIER_0_0 {
                            Set: KSPROPSETID_BtAudio,
                            Id: command.0 as u32,
                            Flags: KSPROPERTY_TYPE_GET,
                        },
                    },
                };
                let mut returned = 0;
                sent |= unsafe {
                    control.KsProperty(
                        &property,
                        size_of::<KSIDENTIFIER>() as u32,
                        null_mut(),
                        0,
                        &mut returned,
                    )
                }
                .is_ok();
            }
        }
    }
    sent
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    #[test]
    fn failed_role_switch_preserves_external_changes_and_communications() {
        for external in [false, true] {
            let ids = RefCell::new([vec![11], vec![12], vec![13]]);
            let status = switch(
                &[21],
                |role| ids.borrow()[role.0 as usize].clone(),
                |role, id| {
                    if role == eMultimedia {
                        if external {
                            ids.borrow_mut()[0] = vec![99];
                        }
                        return false;
                    }
                    ids.borrow_mut()[role.0 as usize] = id.to_vec();
                    true
                },
            );
            assert!(!status);
            assert_eq!(
                ids.into_inner(),
                [vec![if external { 99 } else { 11 }], vec![12], vec![13]]
            );
        }
    }
    #[test]
    fn same_name_without_matching_address_or_container_is_rejected() {
        let good = |path: &str| {
            matches(
                &[1],
                0x00112233ccff,
                &[],
                &[],
                &path.encode_utf16().collect::<Vec<_>>(),
            )
        };
        assert!(good("BTHENUM#DEV_00112233CCFF#"));
        assert!(!good("BTHENUM#DEV_00112233CCFFA"));
        assert!(!good("USB#DEV_00112233CCFF#"));
    }
}
