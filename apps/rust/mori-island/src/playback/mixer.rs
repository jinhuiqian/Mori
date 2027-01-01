//! Core Audio sessions. All COM objects live on the existing media worker.
//! Each explicit volume or mute action resolves current process identities
//! again. No cached PID can redirect a write to a restarted application.
use super::{solo::ChannelView, Text};
use std::{ffi::c_void, ptr::null, rc::Rc};
use windows::{
    core::Interface,
    Win32::{
        Media::Audio::{Endpoints::IAudioMeterInformation, *},
        System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL},
    },
};
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
pub(crate) mod desktop;
mod process;
pub use process::{file_description, original_filename};

#[repr(C)]
pub struct AppView {
    key: Text,
    file: Text,
    path: Text,
    label: Text,
    peak: f32,
    volume: f32,
    pid: u32,
    active: bool,
    muted: bool,
}
const _: () =
    assert!(std::mem::size_of::<AppView>() == 80 && std::mem::offset_of!(AppView, active) == 76);

type AppSink = unsafe extern "C" fn(*mut c_void, &AppView) -> bool;
type ChannelSink = unsafe extern "C" fn(*mut c_void, &ChannelView) -> bool;

#[derive(Clone, Copy)]
struct Level {
    peak: f32,
    volume: f32,
    active: bool,
    muted: bool,
}
impl Level {
    fn merge(&mut self, other: Self) {
        if !other.active {
            return;
        }
        if !self.active {
            *self = other;
            return;
        }
        self.volume = self.volume.max(other.volume);
        self.muted &= other.muted;
        self.peak = self.peak.max(other.peak);
    }
}
struct Source {
    app: Rc<process::App>,
    level: Level,
    pid: u32,
}
impl Source {
    fn view(&self) -> AppView {
        AppView {
            key: Text::borrow(&self.app.key),
            file: Text::borrow(self.app.file()),
            path: Text::borrow(&self.app.path),
            label: Text::borrow(&self.app.label),
            peak: self.level.peak,
            volume: self.level.volume,
            pid: self.pid,
            active: self.level.active,
            muted: self.level.muted,
        }
    }
}
#[derive(Default)]
pub struct Mixer {
    device: Option<IMMDeviceEnumerator>,
    process: process::Processes,
}
impl Mixer {
    fn enumerate(&mut self) -> Option<Vec<(IAudioSessionEnumerator, i32)>> {
        unsafe {
            if self.device.is_none() {
                self.device = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok();
            }
            let enumerator = self.device.as_ref()?;
            let mut endpoints: Vec<IMMDevice> = Vec::with_capacity(4);
            let mut default_id: Option<Vec<u16>> = None;
            if let Ok(speaker) = enumerator.GetDefaultAudioEndpoint(eRender, eConsole) {
                if let Ok(id) = speaker.GetId() {
                    if !id.is_null() {
                        default_id = Some(id.as_wide().to_vec());
                        CoTaskMemFree(Some(id.as_ptr().cast()));
                    }
                }
                endpoints.push(speaker);
            }
            if let Ok(collection) = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) {
                let total = collection.GetCount().unwrap_or(0).min(16);
                for i in 0..total {
                    let Ok(dev) = collection.Item(i) else {
                        continue;
                    };
                    let same = default_id.as_deref().is_some_and(|want| {
                        dev.GetId().ok().is_some_and(|id| {
                            if id.is_null() {
                                return false;
                            }
                            let eq = id.as_wide() == want;
                            CoTaskMemFree(Some(id.as_ptr().cast()));
                            eq
                        })
                    });
                    if !same {
                        endpoints.push(dev);
                    }
                }
            }
            if endpoints.is_empty() {
                self.device = None;
                return None;
            }
            let mut lists = Vec::with_capacity(endpoints.len());
            for speaker in endpoints {
                let Ok(manager) = speaker.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
                    continue;
                };
                let Ok(list) = manager.GetSessionEnumerator() else {
                    continue;
                };
                let Ok(count) = list.GetCount() else {
                    continue;
                };
                lists.push((list, count.clamp(0, 128)));
            }
            (!lists.is_empty()).then_some(lists)
        }
    }

    fn read(
        &mut self,
        now: i64,
        collect: bool,
        ctx: *mut c_void,
        send: AppSink,
        channel: ChannelSink,
    ) -> bool {
        let Some(lists) = self.enumerate() else {
            return false;
        };
        self.process.advance(now);
        let owner = unsafe { GetCurrentProcessId() };
        let Some(sources) = Self::scan(
            Self::all_sessions(lists),
            owner,
            |pid, fallback| self.process.resolve_with(pid, fallback),
            collect,
            |view| unsafe { channel(ctx, view) },
        ) else {
            return false;
        };
        sources.iter().all(|app| unsafe { send(ctx, &app.view()) })
    }
    fn all_sessions(
        lists: Vec<(IAudioSessionEnumerator, i32)>,
    ) -> impl Iterator<Item = IAudioSessionControl> {
        lists.into_iter().flat_map(|(list, count)| {
            (0..count).filter_map(move |i| unsafe { list.GetSession(i) }.ok())
        })
    }
    fn session_id(info: &IAudioSessionControl2) -> Option<Vec<u16>> {
        let raw = unsafe { info.GetSessionIdentifier() }.ok()?;
        if raw.is_null() {
            return None;
        }
        let text = unsafe { raw.as_wide() }.to_vec();
        unsafe { CoTaskMemFree(Some(raw.as_ptr().cast())) };
        (!text.is_empty()).then_some(text)
    }
    fn display_name(control: &IAudioSessionControl) -> Option<Vec<u16>> {
        let raw = unsafe { control.GetDisplayName() }.ok()?;
        if raw.is_null() {
            return None;
        }
        let text = unsafe { raw.as_wide() }.to_vec();
        unsafe { CoTaskMemFree(Some(raw.as_ptr().cast())) };
        (!text.is_empty()).then_some(text)
    }
    fn scan(
        controls: impl Iterator<Item = IAudioSessionControl>,
        owner: u32,
        mut resolve: impl FnMut(
            u32,
            &mut dyn FnMut() -> (Option<Vec<u16>>, Option<Vec<u16>>),
        ) -> Option<Rc<process::App>>,
        collect: bool,
        mut channel: impl FnMut(&ChannelView) -> bool,
    ) -> Option<Vec<Source>> {
        let mut sources: Vec<Source> =
            Vec::with_capacity(controls.size_hint().1.unwrap_or(4).min(12));
        for control in controls {
            let Ok(info) = control.cast::<IAudioSessionControl2>() else {
                continue;
            };
            if unsafe { info.IsSystemSoundsSession() }.0 == 0 {
                continue;
            }
            let Ok(pid) = (unsafe { info.GetProcessId() }) else {
                continue;
            };
            if pid == 0 || pid == owner {
                continue;
            }
            let Ok(state) = (unsafe { control.GetState() }) else {
                continue;
            };
            if state == AudioSessionStateExpired {
                continue;
            }
            let mut fallback = || (Self::session_id(&info), Self::display_name(&control));
            let Some(app) = resolve(pid, &mut fallback) else {
                continue;
            };
            let active = state == AudioSessionStateActive;
            let mut volume = 1.;
            let mut muted = false;
            if let Ok(session) = control.cast::<ISimpleAudioVolume>() {
                if let Ok(gain) = unsafe { session.GetMasterVolume() } {
                    volume = gain;
                    if let Ok(flag) = unsafe { session.GetMute() } {
                        muted = flag.as_bool();
                        if collect && active && !muted && gain > 0. {
                            if let Ok(instance) = unsafe { info.GetSessionInstanceIdentifier() } {
                                if !instance.is_null() {
                                    let name = unsafe { instance.as_wide() };
                                    let view = ChannelView {
                                        app: Text::borrow(&app.key),
                                        instance: Text::borrow(name),
                                        session: control.as_raw(),
                                        volume: session.as_raw(),
                                        eligible: false,
                                    };
                                    let ok = name.is_empty() || channel(&view);
                                    unsafe { CoTaskMemFree(Some(instance.as_ptr().cast())) };
                                    if !ok {
                                        return None;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            let peak = if active {
                control
                    .cast::<IAudioMeterInformation>()
                    .ok()
                    .and_then(|meter| unsafe { meter.GetPeakValue().ok() })
                    .unwrap_or(0.)
            } else {
                0.
            };
            let level = Level {
                peak,
                volume: volume.clamp(0., 1.),
                active,
                muted,
            };
            if let Some(prior) = sources.iter_mut().find(|s| s.app.key == app.key) {
                let was_active = prior.level.active;
                prior.level.merge(level);
                if level.active && (!was_active || level.peak > prior.level.peak) {
                    prior.pid = pid;
                }
            } else {
                sources.push(Source { app, level, pid });
            }
        }
        Some(sources)
    }

    fn has_session(&mut self, pid: u32, key: &[u16]) -> bool {
        if key.is_empty() {
            return false;
        }
        if process::matches(pid, key) {
            return true;
        }
        let Some(lists) = self.enumerate() else {
            return false;
        };
        Self::all_sessions(lists).any(|control| {
            let Ok(info) = control.cast::<IAudioSessionControl2>() else {
                return false;
            };
            let Ok(found) = (unsafe { info.GetProcessId() }) else {
                return false;
            };
            if found != pid {
                return false;
            }
            let id = Self::session_id(&info);
            process::matches_session(found, id.as_deref(), key)
        })
    }

    fn write(&mut self, key: &[u16], volume: Option<f32>, mute: bool) -> bool {
        if key.is_empty() || volume.is_some_and(|v| !v.is_finite()) {
            return false;
        }
        let Some(lists) = self.enumerate() else {
            return false;
        };
        Self::apply(
            Self::all_sessions(lists),
            |pid, id| process::matches_session(pid, id, key),
            volume,
            mute,
        )
    }
    fn apply(
        controls: impl Iterator<Item = IAudioSessionControl>,
        matches: impl Fn(u32, Option<&[u16]>) -> bool,
        volume: Option<f32>,
        mute: bool,
    ) -> bool {
        let mut applied = false;
        for control in controls {
            let Ok(info) = control.cast::<IAudioSessionControl2>() else {
                continue;
            };
            let Ok(pid) = (unsafe { info.GetProcessId() }) else {
                continue;
            };
            if pid == 0 {
                continue;
            }
            let id = Self::session_id(&info);
            if !matches(pid, id.as_deref()) {
                continue;
            }
            let Ok(session) = control.cast::<ISimpleAudioVolume>() else {
                continue;
            };
            applied |= unsafe {
                match volume {
                    Some(v) => session.SetMasterVolume(v.clamp(0., 1.), null()),
                    None => session.SetMute(mute, null()),
                }
            }
            .is_ok();
        }
        applied
    }
}
#[no_mangle]
pub extern "C" fn mori_island_mixer_new() -> *mut Mixer {
    Box::into_raw(Box::default())
}
/// # Safety
/// Release the mixer on its originating COM worker exactly once.
#[no_mangle]
pub unsafe extern "C" fn mori_island_mixer_close(raw: *mut Mixer) {
    if !raw.is_null() {
        drop(unsafe { Box::from_raw(raw) })
    }
}
/// # Safety
/// The callbacks synchronously borrow each app and channel. Retained session
/// pointers must receive an AddRef before the callback returns.
#[no_mangle]
pub unsafe extern "C" fn mori_island_mixer_read(
    mixer: &mut Mixer,
    now: i64,
    collect: bool,
    ctx: *mut c_void,
    send: AppSink,
    channel: ChannelSink,
) -> bool {
    mixer.read(now, collect, ctx, send, channel)
}
/// # Safety
/// The key is a live borrowed UTF-16 executable path from a prior snapshot.
#[no_mangle]
pub unsafe extern "C" fn mori_island_mixer_volume(
    mixer: &mut Mixer,
    key: Text,
    volume: f32,
) -> bool {
    mixer.write(key.units(), Some(volume), false)
}
/// # Safety
/// The key is a live borrowed UTF-16 executable path from a prior snapshot.
#[no_mangle]
pub unsafe extern "C" fn mori_island_mixer_mute(mixer: &mut Mixer, key: Text, mute: bool) -> bool {
    mixer.write(key.units(), None, mute)
}
#[cfg(test)]
mod fixture;
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn active_sessions_own_volume_and_share_the_loudest_peak() {
        let inactive = Level {
            peak: 0.,
            volume: 1.,
            muted: false,
            active: false,
        };
        let mut level = inactive;
        level.merge(Level {
            peak: 0.2,
            volume: 0.5,
            muted: true,
            active: true,
        });
        assert!(level.active && level.muted && level.volume == 0.5);
        level.merge(Level {
            peak: 0.6,
            volume: 0.3,
            muted: false,
            active: true,
        });
        level.merge(inactive);
        assert!(!level.muted && level.volume == 0.5 && level.peak == 0.6);
    }
}
