//! Small, bounded WinRT helpers shared by discovery and user-requested
//! pairing. Completion delegates retain only the one-shot sender.
use std::{sync::mpsc, time::Duration};
use windows::{
    core::{Error, Interface, Result, RuntimeType, GUID, HSTRING},
    Devices::{
        Bluetooth::{BluetoothDevice, BluetoothLEDevice},
        Enumeration::{DeviceInformation, DeviceInformationKind},
        Radios::{Radio, RadioKind, RadioState},
    },
    Foundation::{
        AsyncOperationCompletedHandler, AsyncStatus, Collections::IIterable, IAsyncOperation,
        IPropertyValue,
    },
    Win32::{Foundation::E_ABORT, System::Com::StringFromGUID2},
};
use windows_sys::Win32::System::SystemInformation::GetTickCount64;

pub const KIND: DeviceInformationKind = DeviceInformationKind::AssociationEndpoint;

pub fn ticks() -> u64 {
    unsafe { GetTickCount64() }
}
pub fn wait<T: RuntimeType + 'static>(op: IAsyncOperation<T>, until: u64) -> Result<T> {
    let delay = until.saturating_sub(ticks());
    if delay == 0 {
        let _ = op.Cancel();
        return Err(Error::from_hresult(E_ABORT));
    }
    let (tx, rx) = mpsc::sync_channel(1);
    let handler = AsyncOperationCompletedHandler::<T>::new(move |_, status| {
        let _ = tx.try_send(status);
        Ok(())
    });
    if let Err(e) = op.SetCompleted(&handler) {
        let _ = op.Cancel();
        return Err(e);
    }
    match rx.recv_timeout(Duration::from_millis(delay)) {
        Ok(AsyncStatus::Completed | AsyncStatus::Error) => op.GetResults(),
        _ => {
            let _ = op.Cancel();
            Err(Error::from_hresult(E_ABORT))
        }
    }
}
#[no_mangle]
pub extern "C" fn mori_island_radio() -> u32 {
    const ON: u32 = 1;
    const OFF: u32 = 2;
    const NONE: u32 = 3;
    const UNAVAILABLE: u32 = 4;
    fn read() -> Result<u32> {
        let radios = wait(Radio::GetRadiosAsync()?, ticks() + 500)?;
        let mut state = NONE;
        for radio in radios {
            if radio.Kind()? != RadioKind::Bluetooth {
                continue;
            }
            let value = radio.State()?;
            if value == RadioState::On {
                return Ok(ON);
            }
            state = if value == RadioState::Unknown {
                UNAVAILABLE
            } else {
                OFF
            };
        }
        Ok(state)
    }
    read().unwrap_or(UNAVAILABLE)
}

pub fn selector(le: bool, paired: bool) -> Result<HSTRING> {
    if le {
        BluetoothLEDevice::GetDeviceSelectorFromPairingState(paired)
    } else {
        BluetoothDevice::GetDeviceSelectorFromPairingState(paired)
    }
}
pub fn fields() -> Result<IIterable<HSTRING>> {
    IIterable::try_from(vec![
        HSTRING::from("System.Devices.Aep.DeviceAddress"),
        HSTRING::from("System.Devices.Aep.ContainerId"),
        HSTRING::from("System.Devices.Aep.IsPresent"),
        HSTRING::from("System.Devices.Aep.IsConnected"),
    ])
}
pub fn property(info: &DeviceInformation, key: &str) -> Result<IPropertyValue> {
    info.Properties()?.Lookup(&HSTRING::from(key))?.cast()
}
pub fn address(info: &DeviceInformation) -> u64 {
    let Ok(value) = property(info, "System.Devices.Aep.DeviceAddress").and_then(|v| v.GetString())
    else {
        return 0;
    };
    parse_address(value.as_wide())
}
fn parse_address(value: &[u16]) -> u64 {
    let mut addr = 0;
    let mut count = 0;
    for ch in value.iter().copied() {
        if matches!(ch, 45 | 58) {
            continue;
        }
        let Some(hex) = char::from_u32(ch as u32).and_then(|c| c.to_digit(16)) else {
            return 0;
        };
        count += 1;
        if count > 12 {
            return 0;
        }
        addr = (addr << 4) | u64::from(hex);
    }
    if count == 12 {
        addr
    } else {
        0
    }
}
pub fn container(info: &DeviceInformation) -> Vec<u16> {
    let Ok(value) = property(info, "System.Devices.Aep.ContainerId").and_then(|v| v.GetGuid())
    else {
        return Vec::new();
    };
    if value == GUID::zeroed() {
        return Vec::new();
    }
    let mut out = [0u16; 40];
    if unsafe { StringFromGUID2(&value, &mut out) } != 39 {
        return Vec::new();
    }
    out[..38].to_vec()
}
pub fn safe_label(input: &[u16]) -> Vec<u16> {
    let valid = |&c: &u16| !matches!(c,0..=32|0x202a..=0x202e|0x2066..=0x2069);
    let Some(start) = input.iter().position(valid) else {
        return Vec::new();
    };
    let end = (input.iter().rposition(valid).unwrap_or(start) + 1).min(start + 128);
    let mut label: Vec<_> = input[start..end]
        .iter()
        .map(|c| if valid(c) { *c } else { 32 })
        .collect();
    if label.last().is_some_and(|&c| matches!(c, 0xd800..=0xdbff)) {
        label.pop();
    }
    label
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn device_labels_and_hardware_addresses_keep_the_original_boundaries() {
        let parse = |s: &str| parse_address(&s.encode_utf16().collect::<Vec<_>>());
        assert_eq!(parse("10:23:45:ab:cd:ef"), 0x102345abcdef);
        assert_eq!(parse("10-23-45-ab-cd-ef-0"), 0);
        assert_eq!(parse("10-23-45-ab-cd-zz"), 0);
        let label = |s: &str| {
            String::from_utf16(&safe_label(&s.encode_utf16().collect::<Vec<_>>())).unwrap()
        };
        assert_eq!(label("  \u{202e}Demo\tMouse  "), "Demo Mouse");
        assert_eq!(label(&format!("{}🎵", "X".repeat(127))), "X".repeat(127));
    }
}
