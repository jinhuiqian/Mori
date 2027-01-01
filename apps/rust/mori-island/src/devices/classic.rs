//! Classic Bluetooth profile operations. Both are scoped to a single
//! user-selected paired peer. Neither changes the radio or pairing.
use std::{
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
};
use windows_sys::{
    core::GUID,
    Win32::{
        Devices::Bluetooth::*, Foundation::CloseHandle, Networking::WinSock::*,
        System::IO::DeviceIoControl,
    },
};

pub fn disconnect(address: u64) -> bool {
    if address == 0 || address >> 48 != 0 {
        return false;
    }
    // bthioctl.h BTH_CTL(BTH_IOCTL_BASE + 3), METHOD_BUFFERED, FILE_ANY_ACCESS
    const DISCONNECT: u32 = (0x41 << 16) | (3 << 2);
    let params = BLUETOOTH_FIND_RADIO_PARAMS {
        dwSize: size_of::<BLUETOOTH_FIND_RADIO_PARAMS>() as u32,
    };
    let mut radio = null_mut();
    let handle = unsafe { BluetoothFindFirstRadio(&params, &mut radio) };
    if handle.is_null() {
        return false;
    }
    let mut sent;
    loop {
        let mut returned = 0;
        unsafe {
            sent = DeviceIoControl(
                radio,
                DISCONNECT,
                std::ptr::addr_of!(address).cast(),
                8,
                null_mut(),
                0,
                &mut returned,
                null_mut(),
            ) != 0;
            CloseHandle(radio);
            if sent || BluetoothFindNextRadio(handle, &mut radio) == 0 {
                break;
            }
        }
    }
    unsafe {
        BluetoothFindRadioClose(handle);
    }
    sent
}

pub fn input(address: u64) -> bool {
    if address == 0 || address >> 48 != 0 {
        return false;
    }
    let mut data: WSADATA = unsafe { zeroed() };
    if unsafe { WSAStartup(0x0202, &mut data) } != 0 {
        return false;
    }
    let mut peer: SOCKADDR_BTH = unsafe { zeroed() };
    peer.addressFamily = AF_BTH;
    peer.btAddr = address;
    let mut context = [0u16; 96];
    let mut count = context.len() as u32;
    let mut reached = false;
    unsafe {
        if WSAAddressToStringW(
            std::ptr::addr_of!(peer).cast(),
            size_of::<SOCKADDR_BTH>() as u32,
            null(),
            context.as_mut_ptr(),
            &mut count,
        ) == 0
        {
            let mut hid = GUID::from_u128(0x00001124_0000_1000_8000_00805f9b34fb);
            let mut query: WSAQUERYSETW = zeroed();
            query.dwSize = size_of::<WSAQUERYSETW>() as u32;
            query.dwNameSpace = NS_BTH;
            query.lpServiceClassId = &mut hid;
            query.lpszContext = context.as_mut_ptr();
            let mut lookup = null_mut();
            if WSALookupServiceBeginW(&query, LUP_FLUSHCACHE | LUP_RETURN_BLOB, &mut lookup) == 0 {
                let mut bytes = [0u64; 1024];
                let output = bytes.as_mut_ptr().cast::<WSAQUERYSETW>();
                (*output).dwSize = size_of::<WSAQUERYSETW>() as u32;
                let mut size = std::mem::size_of_val(&bytes) as u32;
                reached = WSALookupServiceNextW(lookup, 0, &mut size, output) == 0;
                WSALookupServiceEnd(lookup);
            }
        }
        WSACleanup();
    }
    reached
}
