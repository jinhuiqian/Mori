//! Media Foundation in frame-server mode. All media and D3D objects stay
//! on the decoder thread. The workspace receives only bounded BGRA samples.
use crate::todo::picture::Pixels;
use std::{
    os::windows::ffi::OsStrExt,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use windows::{
    core::{implement, Error, Interface, Result, BSTR, PCWSTR},
    Win32::{
        Foundation::{E_FAIL, HMODULE, RECT},
        Graphics::{Direct3D::*, Direct3D11::*, Dxgi::Common::*},
        Media::MediaFoundation::*,
        System::Com::*,
    },
};
fn missing() -> Error {
    Error::from(E_FAIL)
}

pub(super) struct Platform(bool);
impl Platform {
    pub fn start() -> Result<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let mut me = Self(false);
            MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
            me.0 = true;
            Ok(me)
        }
    }
}
impl Drop for Platform {
    fn drop(&mut self) {
        unsafe {
            if self.0 {
                let _ = MFShutdown();
            }
            CoUninitialize();
        }
    }
}

#[derive(Default)]
struct Flags {
    failed: std::sync::atomic::AtomicI32,
    waiting: AtomicBool,
}
#[implement(IMFMediaEngineNotify)]
struct Events(Arc<Flags>);
impl IMFMediaEngineNotify_Impl for Events_Impl {
    fn EventNotify(&self, event: u32, param: usize, _detail: u32) -> Result<()> {
        let event = MF_MEDIA_ENGINE_EVENT(event as i32);
        match event {
            MF_MEDIA_ENGINE_EVENT_NOTIFYSTABLESTATE if param != 0 => unsafe {
                if windows_sys::Win32::System::Threading::SetEvent(param as _) == 0 {
                    return Err(Error::from_win32());
                }
            },
            MF_MEDIA_ENGINE_EVENT_ERROR => {
                let code = if (_detail as i32) < 0 {
                    _detail as i32
                } else {
                    E_FAIL.0
                };
                self.0.failed.store(code, Ordering::Release);
                #[cfg(test)]
                eprintln!("Media Foundation event {param} ({_detail:#x})");
            }
            MF_MEDIA_ENGINE_EVENT_BUFFERINGSTARTED => self.0.waiting.store(true, Ordering::Release),
            MF_MEDIA_ENGINE_EVENT_BUFFERINGENDED
            | MF_MEDIA_ENGINE_EVENT_CANPLAY
            | MF_MEDIA_ENGINE_EVENT_SEEKED => self.0.waiting.store(false, Ordering::Release),
            _ => {}
        }
        Ok(())
    }
}

struct Surface {
    size: (u32, u32),
    target: ID3D11Texture2D,
    mapped: ID3D11Texture2D,
}
impl Surface {
    unsafe fn new(device: &ID3D11Device, w: u32, h: u32) -> Result<Self> {
        let mut desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            ..Default::default()
        };
        let (mut target, mut mapped) = (None, None);
        device.CreateTexture2D(&desc, None, Some(&mut target))?;
        desc.Usage = D3D11_USAGE_STAGING;
        desc.BindFlags = 0;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        device.CreateTexture2D(&desc, None, Some(&mut mapped))?;
        Ok(Self {
            size: (w, h),
            target: target.ok_or_else(missing)?,
            mapped: mapped.ok_or_else(missing)?,
        })
    }
    unsafe fn copy(
        &self,
        engine: &IMFMediaEngine,
        ctx: &ID3D11DeviceContext,
        buf: &mut Vec<u8>,
    ) -> Result<Pixels> {
        let (w, h) = self.size;
        let rect = RECT {
            left: 0,
            top: 0,
            right: w as i32,
            bottom: h as i32,
        };
        let black = MFARGB {
            rgbAlpha: 255,
            ..Default::default()
        };
        engine.TransferVideoFrame(&self.target, None, &rect, Some(&black))?;
        ctx.CopyResource(&self.mapped, &self.target);
        let bytes = w as usize * 4;
        buf.resize(bytes * h as usize, 0);
        let mut mem = D3D11_MAPPED_SUBRESOURCE::default();
        ctx.Map(&self.mapped, 0, D3D11_MAP_READ, 0, Some(&mut mem))?;
        let ok = !mem.pData.is_null() && mem.RowPitch as usize >= bytes;
        if ok {
            for (n, line) in buf.chunks_exact_mut(bytes).enumerate() {
                let src = mem.pData.cast::<u8>().add(n * mem.RowPitch as usize);
                std::ptr::copy_nonoverlapping(src, line.as_mut_ptr(), bytes);
            }
        }
        ctx.Unmap(&self.mapped, 0);
        if !ok {
            return Err(missing());
        }
        Ok(Pixels(w as _, h as _, std::mem::take(buf)))
    }
}

pub(super) struct Engine {
    player: IMFMediaEngine,
    source: IMFByteStream,
    context: ID3D11DeviceContext,
    device: ID3D11Device,
    surface: Option<Surface>,
    events: Arc<Flags>,
}
impl Engine {
    pub(super) fn open(path: &Path, volume: f64) -> Result<Self> {
        unsafe {
            let path16 = path
                .as_os_str()
                .encode_wide()
                .chain([0])
                .collect::<Vec<_>>();
            let source = MFCreateFile(
                MF_ACCESSMODE_READ,
                MF_OPENMODE_FAIL_IF_NOT_EXIST,
                MF_FILEFLAGS_NONE,
                PCWSTR(path16.as_ptr()),
            )?;
            Self::from_stream(source, path, volume)
        }
    }
    pub(super) fn from_stream(source: IMFByteStream, path: &Path, volume: f64) -> Result<Self> {
        unsafe {
            let (mut device, mut ctx) = (None, None);
            let create = |driver, d: &mut _, c: &mut _| {
                D3D11CreateDevice(
                    None,
                    driver,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                    None,
                    D3D11_SDK_VERSION,
                    Some(d),
                    None,
                    Some(c),
                )
            };
            create(D3D_DRIVER_TYPE_HARDWARE, &mut device, &mut ctx)
                .or_else(|_| create(D3D_DRIVER_TYPE_WARP, &mut device, &mut ctx))?;
            let device = device.ok_or_else(missing)?;
            let context = ctx.ok_or_else(missing)?;
            let multi = context.cast::<ID3D11Multithread>()?;
            let _ = multi.SetMultithreadProtected(true);
            let mut token = 0;
            let mut manager = None;
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager = manager.ok_or_else(missing)?;
            manager.ResetDevice(&device, token)?;
            let events = Arc::new(Flags::default());
            let notify: IMFMediaEngineNotify = Events(events.clone()).into();
            let mut attrs = None;
            MFCreateAttributes(&mut attrs, 4)?;
            let attrs = attrs.ok_or_else(missing)?;
            attrs.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify)?;
            attrs.SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, &manager)?;
            attrs.SetUINT32(
                &MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT,
                DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32,
            )?;
            let factory: IMFMediaEngineClassFactory =
                CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
            let player =
                factory.CreateInstance(MF_MEDIA_ENGINE_DISABLE_LOCAL_PLUGINS.0 as u32, &attrs)?;
            let me = Self {
                player,
                source,
                context,
                device,
                surface: None,
                events,
            };
            me.player.SetAutoPlay(false)?;
            me.player.SetVolume(volume.clamp(0., 1.))?;
            me.player.SetPreload(MF_MEDIA_ENGINE_PRELOAD_AUTOMATIC)?;
            // This URL is a type hint, never a peer-provided location. The
            // stream is a pinned read-only file or a live Android grant.
            let suffix = path.extension().and_then(|p| p.to_str()).unwrap_or("mp4");
            let label = BSTR::from(format!("file:///mori-preview.{suffix}"));
            me.player
                .cast::<IMFMediaEngineEx>()?
                .SetSourceFromByteStream(&me.source, &label)?;
            // SetSourceFromByteStream already queued the load. A second
            // Load asks Media Engine to reopen the type hint by name.
            Ok(me)
        }
    }
    pub(super) fn command(&self, cmd: super::Control) -> Result<()> {
        use super::Control::*;
        unsafe {
            match cmd {
                Play(on) => {
                    if !on {
                        return self.player.Pause();
                    }
                    if self.player.IsEnded().as_bool() {
                        self.player.SetCurrentTime(0.)?;
                    }
                    self.player.Play()
                }
                Seek(t) => {
                    let duration = self.player.GetDuration();
                    if t.is_finite() && duration.is_finite() && duration > 0. {
                        let pause =
                            self.player.IsPaused().as_bool() || self.player.IsEnded().as_bool();
                        self.player.SetCurrentTime(t.clamp(0., duration))?;
                        if pause {
                            self.player.Pause()?;
                        }
                    }
                    Ok(())
                }
                Volume(v) => self.player.SetVolume(v.clamp(0., 1.)),
            }
        }
    }
    pub(super) fn status(&self) -> Result<super::Status> {
        let code = self.events.failed.load(Ordering::Acquire);
        if code < 0 {
            return Err(Error::from(windows::core::HRESULT(code)));
        }
        let seconds = |v: f64| if v.is_finite() { v.max(0.) } else { 0. };
        unsafe {
            let ended = self.player.IsEnded().as_bool();
            let playing = !ended && !self.player.IsPaused().as_bool();
            Ok(super::Status {
                position: seconds(self.player.GetCurrentTime()),
                duration: seconds(self.player.GetDuration()),
                playing,
                ended,
                waiting: self.player.IsSeeking().as_bool()
                    || playing && self.events.waiting.load(Ordering::Acquire),
                ..Default::default()
            })
        }
    }
    pub(super) fn frame(&mut self, buffer: &mut Vec<u8>, edge: u32) -> Result<Option<Pixels>> {
        unsafe {
            // S_FALSE means the previous texture is still current. The
            // generated convenience method loses that distinction.
            let mut timestamp = 0;
            let hr = (self.player.vtable().OnVideoStreamTick)(self.player.as_raw(), &mut timestamp);
            if hr.0 != 0 {
                return Ok(None);
            }
            let (mut w, mut h) = (0u32, 0u32);
            self.player.GetNativeVideoSize(Some(&mut w), Some(&mut h))?;
            if w == 0 || h == 0 {
                return Ok(None);
            }
            let ratio = (edge.clamp(480, 1920) as f64 / w.max(h) as f64).min(1.);
            let size = (
                ((w as f64 * ratio) as u32).max(1),
                ((h as f64 * ratio) as u32).max(1),
            );
            if self.surface.as_ref().is_none_or(|s| s.size != size) {
                self.surface = Some(Surface::new(&self.device, size.0, size.1)?);
            }
            self.surface
                .as_ref()
                .ok_or_else(missing)?
                .copy(&self.player, &self.context, buffer)
                .map(Some)
        }
    }
}
impl Drop for Engine {
    fn drop(&mut self) {
        unsafe {
            let _ = self.player.SetMuted(true);
            let _ = self.player.Pause();
            let _ = self.player.Shutdown();
            let _ = self.source.Close();
        }
    }
}
