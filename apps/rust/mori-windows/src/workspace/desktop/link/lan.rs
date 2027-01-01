//! Private unicast addresses only. Resolve interfaces on the listener/profile
//! workers; the UI never waits for name resolution or an adapter to come up.
use super::*;
use windows_sys::Win32::{
    Foundation::{ERROR_BUFFER_OVERFLOW, NO_ERROR},
    NetworkManagement::{IpHelper::*, Ndis::IfOperStatusUp},
    Networking::WinSock::{IpDadStatePreferred, AF_INET, SOCKADDR_IN},
};

fn candidates(mut rows: Vec<(Ipv4Addr, bool, u32)>) -> Vec<Ipv4Addr> {
    rows.retain(|(ip, _, _)| ip.is_private());
    rows.sort_by_key(|(ip, gateway, cost)| (!*gateway, *cost, *ip));
    let mut result = Vec::new();
    for (ip, _, _) in rows {
        if !result.contains(&ip) {
            result.push(ip);
        }
    }
    result
}

pub(super) fn addresses() -> Vec<Ipv4Addr> {
    use std::mem::size_of;
    let flags = GAA_FLAG_SKIP_ANYCAST
        | GAA_FLAG_SKIP_MULTICAST
        | GAA_FLAG_SKIP_DNS_SERVER
        | GAA_FLAG_INCLUDE_GATEWAYS;
    let mut size = 16384u32;
    for _ in 0..3 {
        if size > 4 * 1024 * 1024 {
            break;
        }
        // The API returns a linked list with pointers into this aligned buffer.
        let mut storage = vec![0u64; (size as usize).div_ceil(8)];
        let mut current = storage.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        let result = unsafe {
            GetAdaptersAddresses(AF_INET as u32, flags, std::ptr::null(), current, &mut size)
        };
        if result == ERROR_BUFFER_OVERFLOW {
            continue;
        }
        if result != NO_ERROR {
            return vec![];
        }
        let mut rows = Vec::new();
        unsafe {
            while let Some(a) = current.as_ref() {
                current = a.Next;
                if a.OperStatus != IfOperStatusUp
                    || !matches!(a.IfType, IF_TYPE_ETHERNET_CSMACD | IF_TYPE_IEEE80211)
                {
                    continue;
                }
                let mut next = a.FirstUnicastAddress;
                while let Some(u) = next.as_ref() {
                    next = u.Next;
                    if u.DadState != IpDadStatePreferred
                        || u.Address.lpSockaddr.is_null()
                        || u.Address.iSockaddrLength < size_of::<SOCKADDR_IN>() as i32
                    {
                        continue;
                    }
                    let socket = &*u.Address.lpSockaddr.cast::<SOCKADDR_IN>();
                    if socket.sin_family != AF_INET {
                        continue;
                    }
                    let ip = Ipv4Addr::from(socket.sin_addr.S_un.S_addr.to_ne_bytes());
                    rows.push((ip, !a.FirstGatewayAddress.is_null(), a.Ipv4Metric));
                }
            }
        }
        return candidates(rows);
    }
    Vec::new()
}

// The callback has no borrow into application state. Multiple adapter
// notifications coalesce before the next listener iteration.
static REVISION: AtomicU64 = AtomicU64::new(1);
pub(crate) fn changed() {
    REVISION.fetch_add(1, Ordering::Relaxed);
}
unsafe extern "system" fn notice(
    _: *const std::ffi::c_void,
    _: *const MIB_UNICASTIPADDRESS_ROW,
    _: MIB_NOTIFICATION_TYPE,
) {
    changed()
}
pub(super) struct Watch {
    handle: windows_sys::Win32::Foundation::HANDLE,
    revision: u64,
}
impl Watch {
    pub fn start() -> Self {
        let mut handle = std::ptr::null_mut();
        let revision = REVISION.load(Ordering::Relaxed);
        if unsafe {
            NotifyUnicastIpAddressChange(AF_INET, Some(notice), std::ptr::null(), 0, &mut handle)
        } != NO_ERROR
        {
            handle = std::ptr::null_mut();
        }
        Self { handle, revision }
    }
    pub fn dirty(&mut self) -> bool {
        let next = REVISION.load(Ordering::Relaxed);
        std::mem::replace(&mut self.revision, next) != next
    }
    pub fn fallback(&self) -> bool {
        self.handle.is_null()
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                CancelMibChangeNotify2(self.handle);
            }
        }
    }
}

#[cfg(test)]
#[test]
fn usable_lan_addresses_prioritize_gateways_without_losing_hotspots() {
    let a = Ipv4Addr::new(192, 168, 45, 1);
    let b = Ipv4Addr::new(10, 10, 1, 7);
    let c = Ipv4Addr::new(192, 168, 0, 5);
    assert_eq!(
        candidates(vec![
            (a, false, 2),
            (b, true, 20),
            (c, true, 5),
            (b, true, 30),
            (Ipv4Addr::LOCALHOST, true, 0),
            (Ipv4Addr::new(169, 254, 1, 2), false, 1),
            (Ipv4Addr::new(203, 0, 113, 3), true, 1)
        ]),
        vec![c, b, a]
    );
}
