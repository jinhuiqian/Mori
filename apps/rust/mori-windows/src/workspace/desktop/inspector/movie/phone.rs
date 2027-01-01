//! Read-only COM adapter. Clones share the bounded transport, not a seek
//! cursor. Playback never exposes a web server or a peer-supplied URL.
use crate::workspace::desktop::link::gallery::Stream;
use std::{
    ffi::c_void,
    sync::{Arc, Mutex},
};
use windows::{
    core::{implement, Error, Result, HRESULT},
    Win32::{Foundation::*, Media::MediaFoundation::*, System::Com::*},
};

#[implement(IStream)]
struct Reader {
    data: Arc<Stream>,
    at: Mutex<u64>,
}
impl Reader {
    fn create(data: Arc<Stream>, at: u64) -> IStream {
        Self {
            data,
            at: Mutex::new(at),
        }
        .into()
    }
}
pub(super) fn open(data: Arc<Stream>) -> Result<IMFByteStream> {
    let input = Reader::create(data, 0);
    unsafe { MFCreateMFByteStreamOnStream(&input) }
}
impl ISequentialStream_Impl for Reader_Impl {
    fn Read(&self, out: *mut c_void, bytes: u32, read: *mut u32) -> HRESULT {
        if !read.is_null() {
            unsafe {
                read.write(0);
            }
        }
        if bytes == 0 {
            return S_OK;
        }
        if out.is_null() {
            return E_POINTER;
        }
        let Ok(mut at) = self.at.lock() else {
            return STG_E_READFAULT;
        };
        if !self.data.live() {
            return STG_E_REVERTED;
        }
        let len = (bytes as u64).min(self.data.size.saturating_sub(*at)) as usize;
        if len == 0 {
            return S_FALSE;
        }
        // Only write the portion covered by the current media grant.
        let target = unsafe { std::slice::from_raw_parts_mut(out.cast::<u8>(), len) };
        match self.data.read_at(*at, target) {
            Ok(n) => {
                *at += n as u64;
                if !read.is_null() {
                    unsafe {
                        read.write(n as u32);
                    }
                }
                if n == bytes as usize {
                    S_OK
                } else {
                    S_FALSE
                }
            }
            Err(_) => STG_E_READFAULT,
        }
    }
    fn Write(&self, _: *const c_void, _: u32, written: *mut u32) -> HRESULT {
        if !written.is_null() {
            unsafe {
                written.write(0);
            }
        }
        STG_E_ACCESSDENIED
    }
}
impl IStream_Impl for Reader_Impl {
    fn Seek(&self, by: i64, origin: STREAM_SEEK, new_position: *mut u64) -> Result<()> {
        if !self.data.live() {
            return Err(STG_E_REVERTED.into());
        }
        let mut at = self.at.lock().map_err(|_| Error::from(STG_E_READFAULT))?;
        let base = match origin {
            STREAM_SEEK_SET => 0,
            STREAM_SEEK_CUR => *at,
            STREAM_SEEK_END => self.data.size,
            _ => return Err(STG_E_INVALIDFUNCTION.into()),
        };
        *at = base
            .checked_add_signed(by)
            .ok_or_else(|| Error::from(STG_E_INVALIDFUNCTION))?;
        if !new_position.is_null() {
            unsafe {
                new_position.write(*at);
            }
        }
        Ok(())
    }
    fn SetSize(&self, _: u64) -> Result<()> {
        Err(STG_E_ACCESSDENIED.into())
    }
    fn CopyTo(&self, _: Option<&IStream>, _: u64, _: *mut u64, _: *mut u64) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Commit(&self, _: &STGC) -> Result<()> {
        Ok(())
    }
    fn Revert(&self) -> Result<()> {
        Err(STG_E_INVALIDFUNCTION.into())
    }
    fn LockRegion(&self, _: u64, _: u64, _: &LOCKTYPE) -> Result<()> {
        Err(STG_E_INVALIDFUNCTION.into())
    }
    fn UnlockRegion(&self, _: u64, _: u64, _: u32) -> Result<()> {
        Err(STG_E_INVALIDFUNCTION.into())
    }
    fn Stat(&self, stat: *mut STATSTG, _: &STATFLAG) -> Result<()> {
        if stat.is_null() {
            return Err(E_POINTER.into());
        }
        if !self.data.live() {
            return Err(STG_E_REVERTED.into());
        }
        unsafe {
            stat.write(STATSTG {
                r#type: STGTY_STREAM.0 as _,
                cbSize: self.data.size,
                grfMode: STGM_READ,
                ..Default::default()
            });
        }
        Ok(())
    }
    fn Clone(&self) -> Result<IStream> {
        let at = *self.at.lock().map_err(|_| Error::from(STG_E_READFAULT))?;
        Ok(Reader::create(self.data.clone(), at))
    }
}
