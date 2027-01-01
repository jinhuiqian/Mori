//! Short-lived user-requested link, pairing and battery operations. Windows
//! retains ownership of all pairing consent, PIN entry and confirmations.
mod ceremony;
use super::{classic, discovery::PairSource, endpoints, profiles, winrt::*, Device};
use std::{
    ffi::c_void,
    ptr::null,
    sync::{
        atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use windows::{
    core::{Error, Result, RuntimeType},
    Devices::{
        Bluetooth::{GenericAttributeProfile::*, *},
        Enumeration::{
            DeviceInformation, DevicePairingResultStatus as Paired,
            DeviceUnpairingResultStatus as Removed,
        },
    },
    Foundation::IAsyncOperation,
    Storage::Streams::DataReader,
    Win32::{
        Foundation::E_ABORT,
        System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
    },
};
use windows_sys::Win32::System::Threading::{TrySubmitThreadpoolCallback, PTP_CALLBACK_INSTANCE};

pub(super) const UNAVAILABLE: i32 = -1;
pub(super) const SUCCESS: i32 = 0;
pub(super) const CANCELLED: i32 = 1;
pub(super) const DENIED: i32 = 2;
pub(super) const STALE: i32 = 3;
pub(super) const TIMEOUT: i32 = 4;
pub(super) const INVALID_PIN: i32 = 5;
pub(super) const PAIRED_ONLY: i32 = 6;
pub(super) const BUSY: i32 = 7;
pub(super) const NOT_READY: i32 = 8;
pub(super) const UNSUPPORTED: i32 = 9;
pub(super) const REJECTED: i32 = 10;
pub(super) const OTHER_ASSOCIATION: i32 = 11;
pub(super) const DISCONNECT: u32 = 1;
pub(super) const PAIR: u32 = 2;
pub(super) const REMOVE: u32 = 3;
const AUDIO: u32 = 1;
const INPUT: u32 = 2;

pub(super) const PENDING: i32 = -2;
pub(super) struct Job {
    pub device: Device,
    pub deadline: u64,
    pub change: u32,
    battery: bool,
    source: Mutex<Option<PairSource>>,
    prompt: Mutex<Option<ceremony::Prompt>>,
    connect_until: AtomicU64,
    cancelled: AtomicBool,
    result: AtomicI32,
}

impl Job {
    pub fn start(device: &Device, battery: bool, change: u32) -> Arc<Self> {
        Self::spawn(device, battery, change, None)
    }
    pub fn start_pair(device: &Device, source: PairSource) -> Arc<Self> {
        Self::spawn(device, false, PAIR, Some(source))
    }
    fn spawn(device: &Device, battery: bool, change: u32, source: Option<PairSource>) -> Arc<Self> {
        let timeout = match change {
            PAIR => 90_000,
            REMOVE => 15_000,
            DISCONNECT => 6_000,
            _ if battery => 2_600,
            _ => 9_500,
        };
        let task = Arc::new(Self {
            device: device.clone(),
            deadline: ticks().saturating_add(timeout),
            change,
            battery,
            source: Mutex::new(source),
            prompt: Mutex::new(None),
            connect_until: 0.into(),
            cancelled: false.into(),
            result: PENDING.into(),
        });
        // A detached work item owns only the immutable command and result
        // flags. Closing the panel never leaves it with a borrowed HWND or text.
        let raw = Arc::into_raw(task.clone());
        if unsafe { TrySubmitThreadpoolCallback(Some(run), raw.cast_mut().cast(), null()) } == 0 {
            drop(unsafe { Arc::from_raw(raw) });
            task.result.store(UNAVAILABLE, Ordering::Release);
        }
        task
    }
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }
    pub fn result(&self) -> i32 {
        self.result.load(Ordering::Acquire)
    }
    pub fn connecting_after_pair(&self) -> bool {
        self.connect_until.load(Ordering::Acquire) != 0
    }
    fn until(&self) -> u64 {
        match self.connect_until.load(Ordering::Acquire) {
            0 => self.deadline,
            end => end,
        }
    }
}

struct Lease {
    session: GattSession,
    requested: bool,
}
impl Drop for Lease {
    fn drop(&mut self) {
        // Only release a connection request made by this attempt.
        if self.requested {
            let _ = self.session.SetMaintainConnection(false);
        }
        let _ = self.session.Close();
    }
}

fn pair_outcome(status: Paired) -> i32 {
    match status {
        Paired::Paired | Paired::AlreadyPaired => SUCCESS,
        Paired::PairingCanceled => CANCELLED,
        Paired::ConnectionRejected | Paired::RejectedByHandler => REJECTED,
        Paired::AccessDenied => DENIED,
        Paired::NotReadyToPair => NOT_READY,
        Paired::OperationAlreadyInProgress | Paired::TooManyConnections => BUSY,
        Paired::RemoteDeviceHasAssociation => OTHER_ASSOCIATION,
        Paired::RequiredHandlerNotRegistered
        | Paired::AuthenticationNotAllowed
        | Paired::NoSupportedProfiles
        | Paired::ProtectionLevelCouldNotBeMet => UNSUPPORTED,
        Paired::AuthenticationTimeout => TIMEOUT,
        Paired::AuthenticationFailure => INVALID_PIN,
        _ => UNAVAILABLE,
    }
}
// Discovery reports an association endpoint ID. Paired snapshots use a
// container ID. Friendly names can collide and are never a join key.
fn paired_target<'a>(rows: &'a [Device], wanted: &Device, group: &[u16]) -> Option<&'a Device> {
    let mut matching = rows.iter().filter(|row| {
        if !row.paired || row.nearby || row.kind == 4 {
            return false;
        }
        let by_group = !group.is_empty()
            && row
                .id
                .iter()
                .copied()
                .map(profiles::upper)
                .eq(group.iter().copied().map(profiles::upper));
        let by_address = [wanted.classic, wanted.le]
            .into_iter()
            .any(|id| id != 0 && (row.classic == id || row.le == id));
        by_group || by_address
    });
    let only = matching.next()?;
    matching.next().is_none().then_some(only)
}
#[derive(Debug, PartialEq, Eq)]
enum Next {
    Wait,
    Connect,
    Ready,
}
fn follow_up(row: &Device, elapsed: u64, attempted: bool) -> Next {
    if !row.paired || row.nearby {
        return Next::Wait;
    }
    if row.connected {
        // Pairing may open a temporary radio link before Windows exposes
        // the actual controller or mouse interface.
        if row.kind == INPUT && !row.input_ready {
            return Next::Wait;
        }
        return Next::Ready;
    }
    if !attempted && row.can_switch() && elapsed >= 900 {
        return Next::Connect;
    }
    Next::Wait
}
impl Job {
    fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire) || ticks() >= self.until()
    }
    fn await_result<T: RuntimeType + 'static>(&self, op: IAsyncOperation<T>) -> Result<T> {
        if self.cancelled() {
            let _ = op.Cancel();
            return Err(Error::from_hresult(E_ABORT));
        }
        wait(op, self.until())
    }
    fn level(&self, remote: &BluetoothLEDevice) -> Result<i32> {
        if remote.ConnectionStatus()? != BluetoothConnectionStatus::Connected {
            return Ok(UNAVAILABLE);
        }
        let battery = GattServiceUuids::Battery()?;
        let services = self.await_result(
            remote.GetGattServicesForUuidWithCacheModeAsync(battery, BluetoothCacheMode::Cached)?,
        )?;
        if services.Status()? != GattCommunicationStatus::Success {
            return Ok(UNAVAILABLE);
        }
        for service in services.Services()? {
            let request =
                service.GetCharacteristicsForUuidAsync(GattCharacteristicUuids::BatteryLevel()?)?;
            let list = self.await_result(request)?;
            if list.Status()? != GattCommunicationStatus::Success {
                continue;
            }
            for characteristic in list.Characteristics()? {
                let read = self.await_result(
                    characteristic.ReadValueWithCacheModeAsync(BluetoothCacheMode::Uncached)?,
                )?;
                if read.Status()? != GattCommunicationStatus::Success {
                    continue;
                }
                let Ok(buffer) = read.Value() else { continue };
                if buffer.Length()? != 1 {
                    continue;
                }
                let level = DataReader::FromBuffer(&buffer)?.ReadByte()?;
                if level <= 100 {
                    return Ok(level as i32);
                }
            }
        }
        Ok(UNAVAILABLE)
    }

    fn pair(self: &Arc<Self>) -> Result<i32> {
        if !self.device.can_pair() {
            return Ok(STALE);
        }
        let source = self.source.lock().unwrap_or_else(|e| e.into_inner()).take();
        let Some(info) = source.and_then(|s| s.resolve(&self.device)) else {
            return Ok(STALE);
        };
        if info.Id()?.as_wide() != self.device.id.as_slice()
            || safe_label(info.Name()?.as_wide()) != self.device.name.as_slice()
        {
            return Ok(STALE);
        }
        let expected = if self.device.classic != 0 {
            self.device.classic
        } else {
            self.device.le
        };
        if expected != 0 && address(&info) != expected {
            return Ok(STALE);
        }
        let pairing = info.Pairing()?;
        let group = container(&info);
        if !pairing.IsPaired()? {
            if self.cancelled() {
                return Ok(CANCELLED);
            }
            if !pairing.CanPair()? {
                return Ok(NOT_READY);
            }
            let result = self.pair_on_desktop(&pairing.Custom()?)?;
            if result != SUCCESS {
                return Ok(result);
            }
        }
        // An unpaired endpoint can start without a container; ask the same
        // endpoint again once Windows has finished registering the device.
        let group = if group.is_empty() { container(&info) } else { group };
        Ok(self.after_pair(&group))
    }
    fn after_pair(&self, group: &[u16]) -> i32 {
        // Windows may publish the paired container before installing its
        // HID/audio services. Give it a chance to auto-connect, then use the
        // usual connection path at most once. Never change default audio.
        let start = ticks();
        let until = self.deadline.min(start.saturating_add(12_000));
        self.connect_until.store(until, Ordering::Release);
        let mut attempted = false;
        let mut next_probe = start;
        let mut delay = 220;
        while !self.cancelled() {
            if let Some(rows) = profiles::devices() {
                if let Some(peer) = paired_target(&rows, &self.device, group) {
                    let mut target = peer.clone();
                    let audio = peer.kind == AUDIO && peer.classic != 0;
                    if audio {
                        target.connected = endpoints::ready(&peer.id, peer.classic);
                    }
                    let now = ticks();
                    match follow_up(&target, now.saturating_sub(start), attempted || now < next_probe) {
                        Next::Ready => return SUCCESS,
                        Next::Connect if audio && !self.cancelled() => {
                            // Windows often creates the sound endpoint well
                            // after the paired container. Retry enumeration
                            // until one request is accepted; never replay it.
                            attempted = endpoints::request(&peer.id, peer.classic, false);
                            next_probe = now.saturating_add(1_100);
                        }
                        Next::Connect => {
                            attempted = true;
                            let _ = self.connect(peer);
                        }
                        Next::Wait => {}
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(
                delay.min(until.saturating_sub(ticks())),
            ));
            delay = (delay + 150).min(900);
        }
        PAIRED_ONLY
    }
    fn remove(&self) -> Result<i32> {
        if !self.device.can_remove() {
            return Ok(STALE);
        }
        // Re-enumerate the paired set *after* the user's confirmation. Match
        // hardware address and, when available, the stable container GUID.
        for (le, expected) in [(false, self.device.classic), (true, self.device.le)] {
            if expected == 0 {
                continue;
            }
            let query = DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(
                &selector(le, true)?,
                &fields()?,
                KIND,
            )?;
            for peer in self.await_result(query)? {
                if address(&peer) != expected {
                    continue;
                }
                let group = container(&peer);
                if !group.is_empty()
                    && !group.iter().copied().map(profiles::upper).eq(self
                        .device
                        .id
                        .as_slice()
                        .iter()
                        .copied()
                        .map(profiles::upper))
                {
                    continue;
                }
                let pairing = peer.Pairing()?;
                if !pairing.IsPaired()? || self.cancelled() {
                    return Ok(STALE);
                }
                return Ok(match self.await_result(pairing.UnpairAsync()?)?.Status()? {
                    Removed::Unpaired | Removed::AlreadyUnpaired => SUCCESS,
                    Removed::AccessDenied => DENIED,
                    _ => UNAVAILABLE,
                });
            }
        }
        Ok(STALE)
    }
    fn connect_le(&self, address: u64) -> Result<i32> {
        let remote = self.await_result(BluetoothLEDevice::FromBluetoothAddressAsync(address)?)?;
        if !remote.DeviceInformation()?.Pairing()?.IsPaired()? {
            return Ok(UNAVAILABLE);
        }
        if self.battery {
            return self.level(&remote);
        }
        let lease = (|| -> Result<Lease> {
            let session = self.await_result(GattSession::FromDeviceIdAsync(
                &remote.BluetoothDeviceId()?,
            )?)?;
            let mut lease = Lease {
                session,
                requested: false,
            };
            if lease.session.CanMaintainConnection()? && !lease.session.MaintainConnection()? {
                lease.session.SetMaintainConnection(true)?;
                lease.requested = true;
            }
            Ok(lease)
        })()
        .ok();
        if self.cancelled() {
            return Ok(UNAVAILABLE);
        }
        let services = self.await_result(
            remote.GetGattServicesWithCacheModeAsync(BluetoothCacheMode::Uncached)?,
        )?;
        let connected = services.Status()? == GattCommunicationStatus::Success;
        drop(lease);
        Ok(if connected { SUCCESS } else { UNAVAILABLE })
    }
    fn run(self: &Arc<Self>) -> Result<i32> {
        if self.cancelled() {
            return Ok(UNAVAILABLE);
        }
        if self.change == PAIR {
            return self.pair();
        }
        if self.change == REMOVE {
            return self.remove();
        }
        let audio = self.device.kind == AUDIO && self.device.classic != 0;
        if self.change == DISCONNECT {
            if !self.device.can_disconnect() {
                return Ok(STALE);
            }
            if audio && endpoints::request(self.device.id.as_slice(), self.device.classic, true) {
                return Ok(SUCCESS);
            }
            if self.cancelled() {
                return Ok(UNAVAILABLE);
            }
            if self.device.classic != 0 && classic::disconnect(self.device.classic) {
                return Ok(SUCCESS);
            }
            let sent = self.device.le != 0
                && self.device.le != self.device.classic
                && classic::disconnect(self.device.le);
            return Ok(if sent { SUCCESS } else { UNAVAILABLE });
        }
        if self.change != 0 || !self.device.paired {
            return Ok(UNAVAILABLE);
        }
        self.connect(&self.device)
    }
    fn connect(&self, device: &Device) -> Result<i32> {
        if self.cancelled() || !device.paired {
            return Ok(STALE);
        }
        if !self.battery && device.kind == AUDIO && device.classic != 0 {
            return Ok(if endpoints::request(&device.id, device.classic, false) {
                SUCCESS
            } else {
                UNAVAILABLE
            });
        }
        if device.le != 0 {
            return self.connect_le(device.le);
        }
        if !self.battery && device.kind == INPUT && device.classic != 0 {
            let remote =
                self.await_result(BluetoothDevice::FromBluetoothAddressAsync(device.classic)?)?;
            if !remote.DeviceInformation()?.Pairing()?.IsPaired()? {
                return Ok(UNAVAILABLE);
            }
            if !self.cancelled() && classic::input(device.classic) {
                return Ok(SUCCESS);
            }
        }
        Ok(UNAVAILABLE)
    }
}

unsafe extern "system" fn run(_: PTP_CALLBACK_INSTANCE, context: *mut c_void) {
    let job = unsafe { Arc::from_raw(context.cast::<Job>()) };
    let result = if unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok() {
        let outcome = match std::panic::catch_unwind(|| job.run()) {
            Ok(Ok(code)) => code,
            _ if job.connecting_after_pair() => PAIRED_ONLY,
            Ok(Err(e))
                if job.change == PAIR && e.code() == windows::Win32::Foundation::E_ACCESSDENIED =>
            {
                DENIED
            }
            _ if job.change == PAIR && ticks() >= job.deadline => TIMEOUT,
            _ => UNAVAILABLE,
        };
        unsafe {
            RoUninitialize();
        }
        outcome
    } else {
        UNAVAILABLE
    };
    job.result.store(result, Ordering::Release);
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pairing_follows_only_the_identified_device_and_never_repeats_a_link() {
        let wanted = Device {
            id: vec![1],
            name: vec![42],
            nearby: true,
            classic: 11,
            ..Default::default()
        };
        let mut peer = Device {
            id: vec![65],
            name: vec![42],
            classic: 99,
            paired: true,
            kind: AUDIO,
            ..Default::default()
        };
        assert!(paired_target(std::slice::from_ref(&peer), &wanted, &[]).is_none());
        assert!(paired_target(std::slice::from_ref(&peer), &wanted, &[97]).is_some());
        peer.classic = 11;
        assert!(paired_target(std::slice::from_ref(&peer), &wanted, &[]).is_some());
        assert!(paired_target(&[peer.clone(), peer.clone()], &wanted, &[]).is_none());
        assert_eq!(follow_up(&peer, 500, false), Next::Wait);
        assert_eq!(follow_up(&peer, 1100, false), Next::Connect);
        assert_eq!(follow_up(&peer, 1500, true), Next::Wait);
        peer.connected = true;
        assert_eq!(follow_up(&peer, 1600, true), Next::Ready);
        peer.kind = INPUT;
        assert_eq!(follow_up(&peer, 1600, true), Next::Wait);
        peer.input_ready = true;
        assert_eq!(follow_up(&peer, 1900, true), Next::Ready);
        peer.paired = false;
        assert!(paired_target(std::slice::from_ref(&peer), &wanted, &[65]).is_none());
    }
    #[test]
    fn a_windows_consent_result_is_required() {
        assert_eq!(pair_outcome(Paired::Paired), SUCCESS);
        assert_eq!(pair_outcome(Paired::AuthenticationFailure), INVALID_PIN);
        assert_eq!(pair_outcome(Paired::ConnectionRejected), REJECTED);
        assert_eq!(pair_outcome(Paired::PairingCanceled), CANCELLED);
        assert_eq!(pair_outcome(Paired::OperationAlreadyInProgress), BUSY);
        assert_eq!(pair_outcome(Paired::AccessDenied), DENIED);
        assert_eq!(pair_outcome(Paired::AuthenticationTimeout), TIMEOUT);
    }
}
