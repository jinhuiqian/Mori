//! Native status-panel devices and connection state.
mod classic;
pub(crate) mod desktop;
mod discovery;
mod endpoints;
mod job;
mod mouse;
mod profiles;
mod snapshot;
mod winrt;
mod worker;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Text {
    ptr: *const u16,
    len: usize,
}
impl Text {
    fn units(&self) -> &[u16] {
        if self.ptr.is_null() || self.len == 0 || self.len > i32::MAX as usize {
            return &[];
        }
        // All device calls synchronously borrow host-owned UTF-16 strings.
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }
    fn view(s: &[u16]) -> Self {
        Self {
            ptr: s.as_ptr(),
            len: s.len(),
        }
    }
}

/// Keep system radio status distinct from the user's requested change.
/// Values mirror LinkAction in island_status.h.
#[repr(C)]
pub struct Link {
    now: u64,
    deadline: u64,
    action: u32,
    disconnect: bool,
    pending: bool,
    unavailable: bool,
    input: bool,
    classic: bool,
    ready: bool,
    connected: bool,
}
const _: () =
    assert!(std::mem::size_of::<Link>() == 32 && std::mem::offset_of!(Link, connected) == 26);
#[no_mangle]
pub extern "C" fn mori_island_link_progress(s: &mut Link) -> bool {
    const CONNECTING: u32 = 1;
    const DISCONNECTING: u32 = 2;
    const WAKE: u32 = 3;
    const FAILED: u32 = 4;
    const DISCONNECT_FAILED: u32 = 5;
    if s.disconnect {
        // Do not change the paired/connected flags on a command receipt.
        if !s.connected {
            return true;
        }
        if s.now >= s.deadline || s.unavailable {
            s.action = DISCONNECT_FAILED;
            return true;
        }
        s.action = DISCONNECTING;
        return false;
    }
    // SDP may have temporarily connected the radio before the HID profile.
    if s.input && s.classic && !s.ready && (s.pending || s.now.saturating_add(6500) < s.deadline) {
        s.connected = false;
    }
    if s.connected {
        return true;
    }
    if s.now >= s.deadline {
        s.action = if s.input { WAKE } else { FAILED };
        return true;
    }
    s.action = CONNECTING;
    false
}

/// # Safety
/// label is a borrowed UTF-16 string. Only known virtual-driver markers are
/// folded; a physical headset advertising virtual surround is still primary.
#[no_mangle]
pub unsafe extern "C" fn mori_island_secondary_endpoint(
    label: *const u16,
    len: usize,
    input: bool,
    remote: bool,
    display: bool,
) -> bool {
    if remote || (!input && display) {
        return true;
    }
    if label.is_null() || len == 0 || len > 32768 {
        return false;
    }
    let units = unsafe { std::slice::from_raw_parts(label, len) };
    let contains = |token: &&str| {
        units.windows(token.encode_utf16().count()).any(|part| {
            part.iter()
                .copied()
                .map(profiles::upper)
                .eq(token.encode_utf16())
        })
    };
    [
        "VIRTUAL AUDIO",
        "VIRTUAL MICROPHONE",
        "VIRTUAL SPEAKER",
        "虚拟音频",
        "虚拟声卡",
        "虚拟麦克风",
        "VB-AUDIO",
        "VOICEMEETER",
        "TODESK AUDIO",
        "REMOTE AUDIO",
        "远程音频",
    ]
    .iter()
    .any(contains)
        || (!input
            && [
                "NVIDIA HIGH DEFINITION AUDIO",
                "DISPLAY AUDIO",
                "AMD HIGH DEFINITION AUDIO DEVICE",
                "显示器音频",
            ]
            .iter()
            .any(contains))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn connecting_a_gamepad_waits_for_hid_readiness() {
        let mut s = Link {
            now: 100,
            deadline: 8000,
            action: 0,
            disconnect: false,
            pending: true,
            unavailable: false,
            input: true,
            classic: true,
            ready: false,
            connected: true,
        };
        assert!(!mori_island_link_progress(&mut s));
        assert!(!s.connected);
        s.now = 8500;
        assert!(mori_island_link_progress(&mut s));
        assert_eq!(s.action, 3);
        s.ready = true;
        s.connected = true;
        s.action = 0;
        assert!(mori_island_link_progress(&mut s));
        assert!(s.connected);
    }
}

#[derive(Clone, Default, PartialEq, Eq, Debug)]
struct Device {
    id: Vec<u16>,
    name: Vec<u16>,
    battery: i32,
    classic: u64,
    le: u64,
    kind: u32,
    action: u32,
    connected: bool,
    paired: bool,
    input_ready: bool,
    nearby: bool,
}
impl Device {
    fn same_target(&self, other: &Self) -> bool {
        // A live battery reading never changes what pressing the row does.
        self.id == other.id
            && self.name == other.name
            && self.kind == other.kind
            && self.classic == other.classic
            && self.le == other.le
            && self.action == other.action
            && self.paired == other.paired
            && self.connected == other.connected
            && self.input_ready == other.input_ready
            && self.nearby == other.nearby
    }
    fn pending(&self) -> bool {
        matches!(self.action, 1 | 2 | 6 | 7 | 8)
    }
    fn can_remove(&self) -> bool {
        self.paired
            && !self.nearby
            && self.kind != 3
            && !self.id.is_empty()
            && (self.classic != 0 || self.le != 0)
    }
    fn can_pair(&self) -> bool {
        self.nearby && !self.paired && !self.connected && !self.id.is_empty()
    }
    fn can_switch(&self) -> bool {
        self.can_remove() && (self.le != 0 || (self.classic != 0 && self.kind != 0))
    }
    fn can_disconnect(&self) -> bool {
        self.connected && self.can_switch()
    }
    fn command(&self, change: u32) -> bool {
        match change {
            0 => !self.connected && self.can_switch(),
            job::DISCONNECT => self.can_disconnect(),
            job::PAIR => self.can_pair(),
            job::REMOVE => self.can_remove(),
            _ => false,
        }
    }
}
