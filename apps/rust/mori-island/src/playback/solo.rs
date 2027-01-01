//! Solo mode owns temporary mutes only for the exact visible, playing
//! sessions captured by the press. An external unmute always wins.
use super::Text;
use std::{
    ffi::c_void,
    ptr::null,
    slice,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use windows::{
    core::{implement, Interface, Result, GUID, PCWSTR},
    Win32::{Foundation::BOOL, Media::Audio::*},
};

#[implement(IAudioSessionEvents)]
struct Events {
    released: Arc<AtomicBool>,
}
#[allow(non_snake_case)]
impl IAudioSessionEvents_Impl for Events_Impl {
    fn OnSimpleVolumeChanged(&self, _: f32, mute: BOOL, _: *const GUID) -> Result<()> {
        if !mute.as_bool() {
            self.released.store(true, Ordering::Release);
        }
        Ok(())
    }
    fn OnDisplayNameChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnIconPathChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnChannelVolumeChanged(&self, _: u32, _: *const f32, _: u32, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnGroupingParamChanged(&self, _: *const GUID, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnStateChanged(&self, _: AudioSessionState) -> Result<()> {
        Ok(())
    }
    fn OnSessionDisconnected(&self, _: AudioSessionDisconnectReason) -> Result<()> {
        Ok(())
    }
}

#[repr(C)]
pub struct ChannelView {
    pub(super) app: Text,
    pub(super) instance: Text,
    pub(super) session: *mut c_void,
    pub(super) volume: *mut c_void,
    pub(super) eligible: bool,
}
const _: () = assert!(
    std::mem::size_of::<ChannelView>() == 56 && std::mem::offset_of!(ChannelView, eligible) == 48
);

pub(super) struct Channel {
    app: Vec<u16>,
    instance: Vec<u16>,
    session: IAudioSessionControl,
    volume: ISimpleAudioVolume,
}
impl Channel {
    pub(super) fn retain(view: &ChannelView) -> Option<Self> {
        // COM references are cloned rather than looked up again by process ID.
        let session = unsafe { IAudioSessionControl::from_raw_borrowed(&view.session) }?.clone();
        let volume = unsafe { ISimpleAudioVolume::from_raw_borrowed(&view.volume) }?.clone();
        Some(Self {
            app: view.app.units().to_vec(),
            instance: view.instance.units().to_vec(),
            session,
            volume,
        })
    }
    fn ready(&self) -> bool {
        unsafe {
            self.session
                .GetState()
                .is_ok_and(|s| s == AudioSessionStateActive)
                && self.volume.GetMute().is_ok_and(|v| !v.as_bool())
                && self.volume.GetMasterVolume().is_ok_and(|v| v > 0.)
        }
    }
}
struct Saved {
    channel: Channel,
    events: IAudioSessionEvents,
    released: Arc<AtomicBool>,
    registered: bool,
}
impl Saved {
    fn mute(channel: Channel) -> Option<Self> {
        let released = Arc::new(AtomicBool::new(false));
        let events: IAudioSessionEvents = Events {
            released: Arc::clone(&released),
        }
        .into();
        unsafe { channel.session.RegisterAudioSessionNotification(&events) }.ok()?;
        if !channel.ready() || unsafe { channel.volume.SetMute(true, null()) }.is_err() {
            let _ = unsafe { channel.session.UnregisterAudioSessionNotification(&events) };
            return None;
        }
        Some(Self {
            channel,
            events,
            released,
            registered: true,
        })
    }
    fn released(&self) -> bool {
        self.released.load(Ordering::Acquire)
    }
    fn close(&mut self, final_attempt: bool) -> bool {
        if !self.registered {
            return true;
        }
        if !self.released() {
            match unsafe { self.channel.volume.GetMute() } {
                Ok(muted) if muted.as_bool() && !self.released() => {
                    if unsafe { self.channel.volume.SetMute(false, null()) }.is_err()
                        && !final_attempt
                    {
                        return false;
                    }
                }
                Err(_) if !final_attempt => return false,
                _ => {}
            }
        }
        let _ = unsafe {
            self.channel
                .session
                .UnregisterAudioSessionNotification(&self.events)
        };
        self.registered = false;
        true
    }
}
impl Drop for Saved {
    fn drop(&mut self) {
        self.close(true);
    }
}

#[derive(Default)]
pub struct Solo {
    source: Vec<u16>,
    owner: Option<Channel>,
    targets: Vec<Channel>,
    held: Vec<Saved>,
    version: u64,
}
impl Solo {
    pub(super) fn refresh_mixer(&mut self, key: &[u16], channels: &[Channel]) {
        let views = channels
            .iter()
            .map(|v| ChannelView {
                app: Text::borrow(&v.app),
                instance: Text::borrow(&v.instance),
                session: v.session.as_raw(),
                volume: v.volume.as_raw(),
                eligible: v.app != key,
            })
            .collect::<Vec<_>>();
        self.refresh(key, key, &views)
    }
    fn active(&self) -> bool {
        !self.held.is_empty()
    }
    fn ticket(&self) -> u64 {
        if self.active() || !self.targets.is_empty() {
            self.version
        } else {
            0
        }
    }
    fn reset(&mut self) {
        self.held.clear();
        self.targets.clear();
        self.owner = None;
        self.source.clear();
    }
    fn refresh(&mut self, source: &[u16], app: &[u16], channels: &[ChannelView]) {
        if self.active() {
            let Some(owner) = &self.owner else {
                return self.reset();
            };
            // A pause may close the output stream. A replacement session for the
            // same app, or a different selected source, ends the old solo.
            let replaced = !channels
                .iter()
                .any(|c| c.instance.units() == owner.instance)
                && channels.iter().any(|c| c.app.units() == app);
            if source != self.source || (!app.is_empty() && owner.app != app) || replaced {
                return self.reset();
            }
            self.held.retain(|c| !c.released());
            if self.active() {
                return;
            }
            self.reset();
        }
        if source.is_empty() || app.is_empty() {
            return self.reset();
        }
        let Some(owner) = channels.iter().find(|c| c.app.units() == app) else {
            return self.reset();
        };
        let mut targets = channels
            .iter()
            .filter(|c| c.eligible && c.app.units() != app)
            .peekable();
        if targets.peek().is_none() {
            return self.reset();
        }
        let same = self.source == source
            && self
                .owner
                .as_ref()
                .is_some_and(|c| c.instance == owner.instance.units())
            && targets
                .clone()
                .map(|c| c.instance.units())
                .eq(self.targets.iter().map(|c| c.instance.as_slice()));
        let Some(owner) = Channel::retain(owner) else {
            return self.reset();
        };
        self.targets.clear();
        self.targets.extend(targets.filter_map(Channel::retain));
        if self.targets.is_empty() {
            return self.reset();
        }
        if !same {
            self.version = self.version.wrapping_add(1);
        }
        self.source.clear();
        self.source.extend_from_slice(source);
        self.owner = Some(owner);
    }
    fn toggle(&mut self, source: &[u16], ticket: u64) -> bool {
        if ticket == 0 || ticket != self.ticket() || self.source != source {
            return false;
        }
        if self.active() {
            self.version = self.version.wrapping_add(1);
            // A reconfiguring device can reject a write. Keep only failed
            // restores, with a fresh action ticket, for an explicit retry.
            self.held.retain_mut(|saved| !saved.close(false));
            if self.active() {
                return false;
            }
            self.reset();
            return true;
        }
        if !self.owner.as_ref().is_some_and(Channel::ready) {
            return false;
        }
        self.held.reserve(self.targets.len());
        self.held
            .extend(self.targets.drain(..).filter_map(Saved::mute));
        self.version = self.version.wrapping_add(1);
        self.active()
    }
}

#[no_mangle]
pub extern "C" fn mori_island_solo_new() -> *mut Solo {
    Box::into_raw(Box::default())
}
/// # Safety
/// The supplied owner was created by mori_island_solo_new on this media
/// worker. Release it before the worker uninitializes COM.
#[no_mangle]
pub unsafe extern "C" fn mori_island_solo_close(raw: *mut Solo) {
    if !raw.is_null() {
        drop(unsafe { Box::from_raw(raw) })
    }
}
#[no_mangle]
pub extern "C" fn mori_island_solo_reset(state: &mut Solo) {
    state.reset()
}
#[no_mangle]
pub extern "C" fn mori_island_solo_active(state: &Solo) -> bool {
    state.active()
}
#[no_mangle]
pub extern "C" fn mori_island_solo_ticket(state: &Solo) -> u64 {
    state.ticket()
}
/// # Safety
/// The caller keeps the source string, channel array and session interfaces
/// alive until return. Any retained channel obtains its own COM references.
#[no_mangle]
pub unsafe extern "C" fn mori_island_solo_refresh(
    state: &mut Solo,
    source: Text,
    app: Text,
    channels: *const ChannelView,
    n: usize,
) {
    let channels = if n == 0 || channels.is_null() {
        &[]
    } else {
        unsafe { slice::from_raw_parts(channels, n) }
    };
    state.refresh(source.units(), app.units(), channels)
}
/// # Safety
/// The source is a live string supplied by the media worker for this call.
#[no_mangle]
pub unsafe extern "C" fn mori_island_solo_toggle(
    state: &mut Solo,
    source: Text,
    ticket: u64,
) -> bool {
    state.toggle(source.units(), ticket)
}
