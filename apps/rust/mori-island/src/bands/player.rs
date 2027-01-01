//! Optional process-scoped WASAPI meter for the desktop lyrics view.
//! Never opens a recording endpoint or the system mix. The only shared
//! information is the latest set of scalar levels and their timestamp.
use super::{mori_lyrics_bands, Follower, Sound};
use crate::Mix;
use std::{
    mem::{size_of, ManuallyDrop},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::{null, null_mut},
    sync::{Arc, Mutex},
    thread::{Builder, JoinHandle},
    time::{Duration, Instant},
};
use windows::{
    core::{implement, Interface, Result, HRESULT, PROPVARIANT},
    Win32::{Foundation::HANDLE, Media::Audio::*},
};
use windows_sys::Win32::{
    Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::{
        Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED},
        Threading::*,
    },
    UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId},
};

type Levels = Arc<Mutex<Option<(Instant, Sound)>>>;
fn event(manual: bool) -> Option<OwnedHandle> {
    let raw = unsafe { CreateEventW(null(), manual as i32, 0, null()) };
    if raw.is_null() {
        return None;
    }
    Some(unsafe { OwnedHandle::from_raw_handle(raw) })
}
#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Ready {
    event: Arc<OwnedHandle>,
    // Retain the activation parameters through a late callback.
    _params: Arc<AUDIOCLIENT_ACTIVATION_PARAMS>,
}
#[allow(non_snake_case)]
impl IActivateAudioInterfaceCompletionHandler_Impl for Ready_Impl {
    fn ActivateCompleted(&self, _: Option<&IActivateAudioInterfaceAsyncOperation>) -> Result<()> {
        unsafe {
            SetEvent(self.event.as_raw_handle());
        }
        Ok(())
    }
}
fn player(pid: u32) -> Option<OwnedHandle> {
    if pid == 0 {
        return None;
    }
    // The process handle remains open for the session, including activation.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | 0x0010_0000, 0, pid);
        if process.is_null() {
            return None;
        }
        let process = OwnedHandle::from_raw_handle(process);
        let mut path = [0u16; 2048];
        let mut length = path.len() as u32;
        if QueryFullProcessImageNameW(process.as_raw_handle(), 0, path.as_mut_ptr(), &mut length)
            == 0
        {
            return None;
        }
        let path = String::from_utf16_lossy(&path[..length as usize]);
        let name = path.rsplit_once('\\')?.1;
        // QQ Music uses a separate SMTC identity and process. Its PID is
        // supplied only by the matched QQ music session in the mixer.
        if name.eq_ignore_ascii_case("QQMusic.exe") {
            return Some(process);
        }
        if !name.eq_ignore_ascii_case("cloudmusic.exe") {
            return None;
        }
        let mut actual = 0;
        let class = windows_sys::core::w!("OrpheusBrowserHost");
        let w = FindWindowW(class, null());
        if w.is_null() || GetWindowThreadProcessId(w, &mut actual) == 0 || actual != pid {
            return None;
        }
        Some(process)
    }
}

fn request(pid: u32, stop: &OwnedHandle, process: &OwnedHandle) -> Option<IAudioClient> {
    let ready = Arc::new(event(true)?);
    let spec = Arc::new(AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: pid,
                ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
            },
        },
    });
    let handler: IActivateAudioInterfaceCompletionHandler = Ready {
        event: ready.clone(),
        _params: spec.clone(),
    }
    .into();
    let handles = [
        stop.as_raw_handle(),
        process.as_raw_handle(),
        ready.as_raw_handle(),
    ];
    unsafe {
        // VT_BLOB borrows the activation struct. PropVariantClear must not
        // free the backing store, which is owned by the callback's Arc.
        let mut raw: windows_core::imp::PROPVARIANT = std::mem::zeroed();
        raw.Anonymous.Anonymous.vt = 65;
        raw.Anonymous.Anonymous.Anonymous.blob = windows_core::imp::BLOB {
            cbSize: size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
            pBlobData: Arc::as_ptr(&spec).cast_mut().cast(),
        };
        let args = ManuallyDrop::new(PROPVARIANT::from_raw(raw));
        let operation = ActivateAudioInterfaceAsync(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
            &IAudioClient::IID,
            Some(&*args),
            &handler,
        )
        .ok()?;
        if WaitForMultipleObjects(3, handles.as_ptr(), 0, 1800) != WAIT_OBJECT_0 + 2 {
            return None;
        }
        let mut hr = HRESULT::default();
        let mut object = None;
        operation.GetActivateResult(&mut hr, &mut object).ok()?;
        hr.ok().ok()?;
        object?.cast().ok()
    }
}

fn listen(pid: u32, stop: Arc<OwnedHandle>, samples: Levels) -> Option<()> {
    let process = player(pid)?;
    if unsafe { WaitForSingleObject(stop.as_raw_handle(), 0) } != WAIT_TIMEOUT {
        return None;
    }
    let client = request(pid, &stop, &process)?;
    let packet = event(false)?;
    let waits = [
        stop.as_raw_handle(),
        process.as_raw_handle(),
        packet.as_raw_handle(),
    ];
    let format = WAVEFORMATEX {
        wFormatTag: 1,
        nChannels: 2,
        nSamplesPerSec: 48000,
        nAvgBytesPerSec: 192000,
        nBlockAlign: 4,
        wBitsPerSample: 16,
        cbSize: 0,
    };
    let flags = AUDCLNT_STREAMFLAGS_LOOPBACK
        | AUDCLNT_STREAMFLAGS_EVENTCALLBACK
        | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM;
    unsafe {
        client
            .Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 200000, 0, &format, None)
            .ok()?;
        client.SetEventHandle(HANDLE(packet.as_raw_handle())).ok()?;
        let capture: IAudioCaptureClient = client.GetService().ok()?;
        if WaitForMultipleObjects(2, waits.as_ptr(), 0, 0) != WAIT_TIMEOUT {
            return None;
        }
        client.Start().ok()?;
        let mut follower = Follower::default();
        'session: while WaitForMultipleObjects(3, waits.as_ptr(), 0, 3000) == WAIT_OBJECT_0 + 2 {
            while WaitForSingleObject(stop.as_raw_handle(), 0) == WAIT_TIMEOUT {
                match capture.GetNextPacketSize() {
                    Ok(0) => break,
                    Err(_) => break 'session,
                    Ok(_) => {}
                }
                let (mut buffer, mut frames, mut flags) = (null_mut(), 0, 0);
                if capture
                    .GetBuffer(&mut buffer, &mut frames, &mut flags, None, None)
                    .is_err()
                {
                    break 'session;
                }
                if frames == 0 {
                    break;
                }
                if flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32 != 0 {
                    follower = Follower::default();
                }
                let pcm = if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                    null()
                } else {
                    buffer.cast::<i16>()
                };
                // GetBuffer owns the samples until ReleaseBuffer. No slices
                // escape this iteration and no audio is written to disk.
                let changed = frames <= 144000 && mori_lyrics_bands(&mut follower, pcm, frames);
                if capture.ReleaseBuffer(frames).is_err() {
                    break 'session;
                }
                if changed {
                    if let Ok(mut slot) = samples.lock() {
                        *slot = follower
                            .sound
                            .available
                            .then(|| (Instant::now(), follower.sound));
                    }
                }
            }
        }
        let _ = client.Stop();
    }
    Some(())
}
struct Session {
    shutdown: Arc<OwnedHandle>,
    levels: Levels,
    thread: JoinHandle<()>,
}
impl Session {
    fn open(pid: u32) -> Option<Self> {
        // Unit tests inject envelopes. They never open a playback session.
        if cfg!(test) {
            return None;
        }
        let shutdown = Arc::new(event(true)?);
        let stop = shutdown.clone();
        let levels = Levels::default();
        let data = levels.clone();
        let thread = Builder::new()
            .name("Mori lyric levels".into())
            .spawn(move || {
                if unsafe { CoInitializeEx(null(), COINIT_MULTITHREADED as u32) } >= 0 {
                    listen(pid, stop, data);
                    unsafe { CoUninitialize() }
                }
            })
            .ok()?;
        Some(Self {
            shutdown,
            levels,
            thread,
        })
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        // Signal, never join an audio driver from the UI thread.
        unsafe {
            SetEvent(self.shutdown.as_raw_handle());
        }
    }
}

#[derive(Default)]
pub(crate) struct Player {
    session: Option<Session>,
    pid: u32,
    retry: u64,
    last: i64,
    average: f32,
    onset: Option<u64>,
    strength: f32,
}
impl Player {
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }
    fn peak(&mut self, value: f32, sample: i64, now: u64) -> f32 {
        if self.last != sample {
            self.last = sample;
            let peak = value.clamp(0., 1.);
            let change = peak - (self.average * 1.22).max(0.025);
            if change > 0.025 && self.onset.is_none_or(|t| now.saturating_sub(t) > 180) {
                self.onset = Some(now);
                self.strength = (change * 3.4).min(1.);
            }
            self.average += (peak - self.average) * if peak > self.average { 0.42 } else { 0.19 };
        }
        self.onset.map_or(0., |t| {
            let v = 1. - (now.saturating_sub(t) as f32 / 420.).min(1.);
            self.strength * v * v
        })
    }
    pub(crate) fn sample(&mut self, mix: &Mix, now: u64, enabled: bool) -> (Sound, f32) {
        let row = mix
            .current
            .as_ref()
            .filter(|r| enabled && !r.muted && r.volume > 0.);
        let Some(row) = row else {
            self.clear();
            return Default::default();
        };
        if self.pid != mix.media_pid {
            self.clear();
            self.pid = mix.media_pid;
        }
        let pulse = self.peak(row.peak, mix.sampled, now);
        if self.pid == 0 {
            return (Sound::default(), pulse);
        }
        if self
            .session
            .as_ref()
            .is_some_and(|s| s.thread.is_finished())
        {
            self.session = None;
            self.retry = now.saturating_add(30_000);
        }
        if self.session.is_none() && now >= self.retry {
            self.session = Session::open(self.pid);
            if self.session.is_none() {
                self.retry = now.saturating_add(30_000);
            }
        }
        let sound = self
            .session
            .as_ref()
            .and_then(|s| {
                let (at, mut sound) = (*s.levels.try_lock().ok()?)?;
                let age = at.elapsed();
                if age > Duration::from_millis(350) {
                    return None;
                }
                sound.age_ms = age.as_millis() as i32;
                Some(sound)
            })
            .unwrap_or_default();
        (sound, pulse)
    }
}
#[test]
fn scalar_bands_and_fallback_decay_do_not_replay_the_same_peak() {
    let mut watcher = Player::default();
    let mut m = Mix {
        current: Some(crate::AudioRow {
            peak: 0.75,
            volume: 1.,
            ..Default::default()
        }),
        sampled: 10,
        ..Default::default()
    };
    assert_eq!(watcher.sample(&m, 1000, true).1, 1.);
    assert_eq!(watcher.sample(&m, 1210, true).1, 0.25);
    assert_eq!(watcher.sample(&m, 1421, true).1, 0.);
    m.sampled = 11;
    m.current.as_mut().unwrap().muted = true;
    assert_eq!(watcher.sample(&m, 1700, true).1, 0.);
    assert!(watcher.onset.is_none() && watcher.session.is_none());
    let mut follower = Follower::default();
    let mut block = [0i16; 1920];
    for (i, sample) in block.chunks_exact_mut(2).enumerate() {
        let amplitude = (0.13 * i as f32).sin() * 9800.;
        sample.fill(amplitude as i16);
    }
    for _ in 0..18 {
        unsafe {
            mori_lyrics_bands(&mut follower, block.as_ptr(), 960);
        }
    }
    assert!(follower.sound.available && follower.sound.middle > 0.);
    unsafe {
        mori_lyrics_bands(&mut follower, null(), 96_000);
    }
    assert!(!follower.sound.available);
}
