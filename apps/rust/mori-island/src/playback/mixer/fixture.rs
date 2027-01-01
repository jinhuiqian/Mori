//! Synthetic COM sessions only. This test never opens an audio endpoint,
//! inspects live processes, registers callbacks or writes system settings.
#![allow(non_snake_case)]
use super::*;
use std::cell::Cell;
use windows::{
    core::{implement, Result, GUID, HRESULT, PCWSTR, PWSTR},
    Win32::{
        Foundation::{BOOL, E_NOTIMPL},
        Media::Audio::Endpoints::IAudioMeterInformation_Impl,
        System::Com::CoTaskMemAlloc,
    },
};

#[implement(IAudioSessionControl2, ISimpleAudioVolume, IAudioMeterInformation)]
struct Session {
    id: u32,
    active: bool,
    system: bool,
    volume: Cell<f32>,
    mute: Cell<bool>,
    peak: f32,
}
impl IAudioSessionControl_Impl for Session_Impl {
    fn GetState(&self) -> Result<AudioSessionState> {
        Ok(if self.active {
            AudioSessionStateActive
        } else {
            AudioSessionStateInactive
        })
    }
    fn GetDisplayName(&self) -> Result<PWSTR> {
        Err(E_NOTIMPL.into())
    }
    fn SetDisplayName(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn GetIconPath(&self) -> Result<PWSTR> {
        Err(E_NOTIMPL.into())
    }
    fn SetIconPath(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn GetGroupingParam(&self) -> Result<GUID> {
        Err(E_NOTIMPL.into())
    }
    fn SetGroupingParam(&self, _: *const GUID, _: *const GUID) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn RegisterAudioSessionNotification(&self, _: Option<&IAudioSessionEvents>) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn UnregisterAudioSessionNotification(&self, _: Option<&IAudioSessionEvents>) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}
impl IAudioSessionControl2_Impl for Session_Impl {
    fn GetSessionIdentifier(&self) -> Result<PWSTR> {
        Err(E_NOTIMPL.into())
    }
    fn GetSessionInstanceIdentifier(&self) -> Result<PWSTR> {
        let name = [self.id as u16, 0];
        let out = unsafe { CoTaskMemAlloc(std::mem::size_of_val(&name)) }.cast::<u16>();
        if out.is_null() {
            return Err(E_NOTIMPL.into());
        }
        unsafe {
            std::ptr::copy_nonoverlapping(name.as_ptr(), out, name.len());
        }
        Ok(PWSTR(out))
    }
    fn GetProcessId(&self) -> Result<u32> {
        Ok(self.id)
    }
    fn IsSystemSoundsSession(&self) -> HRESULT {
        HRESULT(i32::from(!self.system))
    }
    fn SetDuckingPreference(&self, _: BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}
impl ISimpleAudioVolume_Impl for Session_Impl {
    fn SetMasterVolume(&self, v: f32, _: *const GUID) -> Result<()> {
        self.volume.set(v);
        Ok(())
    }
    fn GetMasterVolume(&self) -> Result<f32> {
        Ok(self.volume.get())
    }
    fn SetMute(&self, m: BOOL, _: *const GUID) -> Result<()> {
        self.mute.set(m.as_bool());
        Ok(())
    }
    fn GetMute(&self) -> Result<BOOL> {
        Ok(self.mute.get().into())
    }
}
impl IAudioMeterInformation_Impl for Session_Impl {
    fn GetPeakValue(&self) -> Result<f32> {
        Ok(self.peak)
    }
    fn GetMeteringChannelCount(&self) -> Result<u32> {
        Err(E_NOTIMPL.into())
    }
    fn GetChannelsPeakValues(&self, _: u32, _: *mut f32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn QueryHardwareSupport(&self) -> Result<u32> {
        Err(E_NOTIMPL.into())
    }
}
fn channel(id: u32, active: bool, volume: f32, muted: bool, peak: f32) -> IAudioSessionControl {
    let row: IAudioSessionControl2 = Session {
        id,
        active,
        system: id == 100,
        volume: volume.into(),
        mute: muted.into(),
        peak,
    }
    .into();
    row.cast().unwrap()
}

#[test]
fn real_com_boundary_respects_session_identity_and_user_mutes() {
    let rows = [
        channel(91, true, 0.2, false, 0.8),
        channel(92, true, 0.7, true, 0.2),
        channel(93, false, 0.9, false, 0.9),
        channel(94, true, 0.4, false, 0.1),
        channel(95, true, 0.3, false, 0.4),
        channel(100, true, 0.4, false, 0.5),
    ];
    let name = |id| if id < 94 { "player" } else { "other" };
    let mut eligible = Vec::new();
    let source = Mixer::scan(
        rows.iter().cloned(),
        95,
        |id, _| {
            assert_ne!(id, 100);
            assert_ne!(id, 95);
            let label = name(id).encode_utf16().collect::<Vec<_>>();
            Some(Rc::new(process::App {
                path: label.clone(),
                key: label.clone(),
                label: label.into(),
            }))
        },
        true,
        |row| {
            eligible.push(row.instance.units()[0]);
            true
        },
    )
    .unwrap();
    assert_eq!(source.len(), 2);
    assert_eq!(eligible, [91, 94]);
    assert_eq!(source[0].level.peak, 0.8);
    assert_eq!(source[0].level.volume, 0.7);
    assert!(!source[0].level.muted);
    assert!(Mixer::apply(
        rows.iter().cloned(),
        |pid, _| pid == 94,
        Some(0.61),
        false
    ));
    assert!(Mixer::apply(
        rows.iter().cloned(),
        |pid, _| pid == 94,
        None,
        true
    ));
    let read = |i: usize| {
        let v = rows[i].cast::<ISimpleAudioVolume>().unwrap();
        unsafe { (v.GetMasterVolume().unwrap(), v.GetMute().unwrap().as_bool()) }
    };
    assert_eq!(read(0), (0.2, false));
    assert_eq!(read(1), (0.7, true));
    assert_eq!(read(3), (0.61, true));
    assert!(!Mixer::apply(
        rows.iter().cloned(),
        |_, _| false,
        None,
        false
    ));
    assert_eq!(read(3), (0.61, true));
}
