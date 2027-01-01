//! One authenticated, cancellable pipe per phone projection. The decoder
//! thread is the only reader. The job owner keeps the stop event alive.
use std::{
    ffi::{c_char, c_void, CStr},
    mem::zeroed,
    ptr::{null, null_mut},
    slice,
};
use windows_sys::Win32::{
    Foundation::*,
    Storage::FileSystem::*,
    System::{
        Pipes::GetNamedPipeServerProcessId, SystemInformation::GetTickCount64, Threading::*, IO::*,
    },
};
type Failure = &'static CStr;

pub struct Pipe {
    file: HANDLE,
    event: HANDLE,
    stop: HANDLE,
}

impl Drop for Pipe {
    fn drop(&mut self) {
        unsafe {
            if self.file != INVALID_HANDLE_VALUE {
                CloseHandle(self.file);
            }
            if !self.event.is_null() {
                CloseHandle(self.event);
            }
        }
    }
}

fn hex(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

unsafe fn connect(name: &[u8], encoded: &[u8], pid: u32, stop: HANDLE) -> Result<Pipe, Failure> {
    let Some(suffix) = name.strip_prefix(b"Mori.Mirror.") else {
        return Err(c"mirror_endpoint");
    };
    if suffix.len() != 32 || encoded.len() != 64 || stop.is_null() || pid == 0 {
        return Err(c"mirror_endpoint");
    }
    if !suffix.iter().all(u8::is_ascii_hexdigit) {
        return Err(c"mirror_name");
    }
    let mut token = [0u8; 32];
    for (byte, digits) in token.iter_mut().zip(encoded.chunks_exact(2)) {
        *byte = (hex(digits[0]).ok_or(c"mirror_token")? << 4)
            | hex(digits[1]).ok_or(c"mirror_token")?;
    }
    let path: Vec<u16> = br"\\.\pipe\"
        .iter()
        .chain(name)
        .map(|b| u16::from(*b))
        .chain([0])
        .collect();
    let deadline = GetTickCount64() + 10_000;
    let mut client = Pipe {
        file: INVALID_HANDLE_VALUE,
        event: null_mut(),
        stop,
    };
    loop {
        if WaitForSingleObject(stop, 0) != WAIT_TIMEOUT || GetTickCount64() >= deadline {
            return Err(c"mirror_connect_cancelled");
        }
        client.file = CreateFileW(
            path.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            0,
            null(),
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
            null_mut(),
        );
        if client.file != INVALID_HANDLE_VALUE {
            break;
        }
        if !matches!(GetLastError(), ERROR_PIPE_BUSY | ERROR_FILE_NOT_FOUND) {
            return Err(c"mirror_connect");
        }
        if WaitForSingleObject(stop, 25) != WAIT_TIMEOUT {
            return Err(c"mirror_connect_cancelled");
        }
    }
    let mut server = 0;
    if GetNamedPipeServerProcessId(client.file, &mut server) == 0 || server != pid {
        return Err(c"mirror_peer");
    }
    client.event = CreateEventW(null(), 1, 0, null());
    if client.event.is_null() {
        return Err(c"mirror_event");
    }
    let sent = client.transfer(&mut token, true, deadline);
    for b in &mut token {
        std::ptr::write_volatile(b, 0);
    }
    sent?;
    let mut reply = [0u8; 1];
    client.transfer(&mut reply, false, deadline)?;
    if reply[0] != 1 {
        return Err(c"mirror_auth");
    }
    Ok(client)
}

impl Pipe {
    unsafe fn transfer(
        &mut self,
        bytes: &mut [u8],
        write: bool,
        deadline: u64,
    ) -> Result<(), Failure> {
        let mut offset = 0;
        let handles = [self.stop, self.event];
        while offset < bytes.len() {
            if WaitForSingleObject(self.stop, 0) != WAIT_TIMEOUT || GetTickCount64() >= deadline {
                return Err(c"mirror_cancelled");
            }
            let mut op: OVERLAPPED = zeroed();
            op.hEvent = self.event;
            ResetEvent(self.event);
            let mut count = 0;
            let ask = (bytes.len() - offset).min(65_536) as u32;
            let buf = bytes.as_mut_ptr().add(offset);
            let mut success = if write {
                WriteFile(self.file, buf, ask, &mut count, &mut op)
            } else {
                ReadFile(self.file, buf, ask, &mut count, &mut op)
            };
            if success == 0 && GetLastError() == ERROR_IO_PENDING {
                let remaining = deadline
                    .saturating_sub(GetTickCount64())
                    .min(u32::MAX as u64) as u32;
                if WaitForMultipleObjects(2, handles.as_ptr(), 0, remaining) != WAIT_OBJECT_0 + 1 {
                    // The stack OVERLAPPED and caller buffer must outlive
                    // completion, even when a stop races an arriving frame.
                    CancelIoEx(self.file, &op);
                    GetOverlappedResult(self.file, &op, &mut count, 1);
                    return Err(c"mirror_cancelled");
                }
                success = GetOverlappedResult(self.file, &op, &mut count, 0);
            }
            if success == 0 || count == 0 || count > ask {
                return Err(c"mirror_disconnected");
            }
            offset += count as usize;
        }
        Ok(())
    }
}

#[no_mangle]
pub unsafe extern "C" fn mori_mirror_connect(
    name: *const u8,
    len: usize,
    token: *const u8,
    bytes: usize,
    pid: u32,
    stop: HANDLE,
    out: &mut *mut c_void,
) -> *const c_char {
    *out = null_mut();
    if len != 48 || bytes != 64 || name.is_null() || token.is_null() {
        return c"mirror_endpoint".as_ptr();
    }
    match connect(
        slice::from_raw_parts(name, len),
        slice::from_raw_parts(token, bytes),
        pid,
        stop,
    ) {
        Ok(pipe) => {
            *out = Box::into_raw(Box::new(pipe)).cast();
            null()
        }
        Err(e) => e.as_ptr(),
    }
}

#[no_mangle]
pub unsafe extern "C" fn mori_mirror_read(
    pipe: &mut Pipe,
    bytes: *mut u8,
    len: usize,
    deadline: u64,
) -> *const c_char {
    if len > 8 * 1024 * 1024 || bytes.is_null() {
        return c"mirror_packet".as_ptr();
    }
    match pipe.transfer(slice::from_raw_parts_mut(bytes, len), false, deadline) {
        Ok(()) => null(),
        Err(e) => e.as_ptr(),
    }
}

#[no_mangle]
pub unsafe extern "C" fn mori_mirror_disconnect(pipe: *mut Pipe) {
    if !pipe.is_null() {
        drop(Box::from_raw(pipe))
    }
}
