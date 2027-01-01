//! Single-use local pipe for the explicit Windows volume query. The
//! application sends only a drive letter and expected identities *after*
//! verifying the peer. No path, program, or write operation is accepted.
use super::*;
use std::{
    io::Write,
    os::windows::io::{FromRawHandle, OwnedHandle},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    Security::*,
    System::{Com::*, Pipes::*, Threading::*, IO::DeviceIoControl},
    UI::{
        Shell::{
            ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS,
            SHELLEXECUTEINFOW,
        },
        WindowsAndMessaging::SW_HIDE,
    },
};
pub(crate) const ARG: &str = "--disk-layout-reader";
const QUERY_LAYOUT: u32 = 0x90277;
const START: &str = "无法启动磁盘快扫，请重试。";
fn name(parent: u32, nonce: &str) -> Result<Vec<u16>> {
    if parent == 0 || nonce.len() != 32 || !nonce.bytes().all(|v| v.is_ascii_hexdigit()) {
        return Err(START);
    }
    Ok(crate::data::wide(&format!(
        r"\\.\pipe\Mori.ReadLayout.{parent}.{nonce}"
    )))
}
fn server(id: u32, nonce: &str) -> Result<File> {
    let pipe = name(id, nonce)?;
    let h = unsafe {
        CreateNamedPipeW(
            pipe.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            4096,
            512 << 10,
            0,
            null(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        return Err(START);
    }
    Ok(unsafe { File::from_raw_handle(h) })
}
fn token(handle: HANDLE, access: u32) -> Result<OwnedHandle> {
    let mut raw = null_mut();
    if unsafe { OpenProcessToken(handle, access, &mut raw) } == 0 {
        return Err(START);
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
}
fn account(handle: HANDLE) -> Result<[u8; 68]> {
    let t = token(handle, TOKEN_QUERY)?;
    let mut storage = [0u64; 64];
    let mut size = 0;
    unsafe {
        if GetTokenInformation(
            t.as_raw_handle(),
            TokenUser,
            storage.as_mut_ptr().cast(),
            size_of_val(&storage) as u32,
            &mut size,
        ) == 0
        {
            return Err(START);
        }
        let user = &*storage.as_ptr().cast::<TOKEN_USER>();
        let mut data = [0u8; 68];
        if CopySid(data.len() as u32, data.as_mut_ptr().cast(), user.User.Sid) == 0 {
            return Err(START);
        }
        Ok(data)
    }
}
fn program(handle: HANDLE) -> Result<Vec<u16>> {
    let mut path = vec![0; 32768];
    let mut n = path.len() as u32;
    if unsafe { QueryFullProcessImageNameW(handle, 0, path.as_mut_ptr(), &mut n) } == 0 {
        return Err(START);
    }
    path.truncate(n as usize);
    Ok(path)
}
fn client(parent: u32, nonce: &str) -> Result<File> {
    let addr = name(parent, nonce)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .security_qos_flags(SECURITY_IDENTIFICATION)
        .open(OsString::from_wide(&addr[..addr.len() - 1]))
        .map_err(|_| START)?;
    let mut id = 0;
    let h = unsafe {
        if GetNamedPipeServerProcessId(file.as_raw_handle(), &mut id) == 0 || id != parent {
            return Err(START);
        }
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE, 0, id);
        if h.is_null() {
            return Err(START);
        }
        OwnedHandle::from_raw_handle(h)
    };
    let me = unsafe { GetCurrentProcess() };
    if account(me)? != account(h.as_raw_handle())?
        || program(me)? != program(h.as_raw_handle())?
        || unsafe { WaitForSingleObject(h.as_raw_handle(), 0) } != WAIT_TIMEOUT
    {
        return Err(START);
    }
    Ok(file)
}
fn accept(pipe: &File, id: u32, job: &Work) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(20);
    let h = pipe.as_raw_handle();
    loop {
        if !job.checkpoint() {
            return Err(CANCEL);
        }
        if Instant::now() >= deadline {
            return Err(START);
        }
        let mut client_pid = 0;
        unsafe {
            let connected = ConnectNamedPipe(h, null_mut()) != 0;
            let err = GetLastError();
            if connected || err == ERROR_PIPE_CONNECTED {
                if GetNamedPipeClientProcessId(h, &mut client_pid) != 0 && client_pid == id {
                    if SetNamedPipeHandleState(h, &PIPE_WAIT, null(), null()) == 0 {
                        return Err(START);
                    }
                    return Ok(());
                }
                DisconnectNamedPipe(h);
            } else if err == ERROR_NO_DATA {
                DisconnectNamedPipe(h);
            } else if err != ERROR_PIPE_LISTENING {
                return Err(START);
            }
        }
        std::thread::sleep(Duration::from_millis(12));
    }
}
pub(super) fn open(drive: u8, serial: u32, root: u64, job: &Work) -> Result<File> {
    if cfg!(test) || job.hwnd == 0 || !drive.is_ascii_uppercase() || !job.checkpoint() {
        return Err(START);
    }
    let current = std::env::current_exe().map_err(|_| START)?;
    if !plain_path(&current) {
        return Err(START);
    }
    let host = path16(&current);
    let dir = path16(current.parent().ok_or(START)?);
    let parent = std::process::id();
    let nonce = crate::todo::draft::id().ok_or(START)?;
    let mut pipe = server(parent, &nonce)?;
    let args = crate::data::wide(&format!("{ARG} {parent} {nonce}"));
    let child = unsafe {
        let mut exec: SHELLEXECUTEINFOW = zeroed();
        exec.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        exec.hwnd = job.hwnd as HWND;
        exec.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC;
        exec.lpVerb = windows_sys::core::w!("runas");
        exec.lpFile = host.as_ptr();
        exec.lpParameters = args.as_ptr();
        exec.lpDirectory = dir.as_ptr();
        exec.nShow = SW_HIDE;
        if CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) < 0 {
            return Err(START);
        }
        let ok = ShellExecuteExW(&mut exec);
        let err = GetLastError();
        CoUninitialize();
        if ok == 0 || exec.hProcess.is_null() {
            return Err(if err == ERROR_CANCELLED {
                "已取消管理员授权。"
            } else {
                START
            });
        }
        OwnedHandle::from_raw_handle(exec.hProcess)
    };
    let pid = unsafe { GetProcessId(child.as_raw_handle()) };
    if pid == 0 {
        return Err(START);
    }
    accept(&pipe, pid, job)?;
    // Withhold the request if the user left the page during consent.
    if !job.checkpoint() {
        return Err(CANCEL);
    }
    pipe.write_all(&[drive])
        .and_then(|()| pipe.write_all(&serial.to_le_bytes()))
        .and_then(|()| pipe.write_all(&root.to_le_bytes()))
        .map_err(|_| LOST)?;
    Ok(pipe)
}

// NTFS requires the Windows volume query privilege. Enable only this one
// in the short-lived, already approved reader, never the resident host.
fn volume_query() -> Result<()> {
    unsafe {
        let current = token(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY)?;
        let mut state: TOKEN_PRIVILEGES = zeroed();
        state.PrivilegeCount = 1;
        if LookupPrivilegeValueW(null(), SE_MANAGE_VOLUME_NAME, &mut state.Privileges[0].Luid) == 0
        {
            return Err(UNAVAILABLE);
        }
        state.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
        if AdjustTokenPrivileges(
            current.as_raw_handle(),
            0,
            &state,
            0,
            null_mut(),
            null_mut(),
        ) == 0
            || GetLastError() != 0
        {
            return Err(UNAVAILABLE);
        }
    }
    Ok(())
}
fn stream(pipe: &mut File, request: &[u8; 13]) -> Result<()> {
    let drive = request[0];
    if !drive.is_ascii_uppercase() {
        return Err(BAD);
    }
    let path = PathBuf::from(format!("{}:\\", drive as char));
    let serial = u32_at(request, 1)?;
    let root = u64_at(request, 5)?;
    let validate = || -> Result<()> {
        let data = Volume::read(path.clone()).ok_or(CHANGED)?;
        if !data.fast || data.serial != serial || !plain_path(&path) || root == 0 {
            return Err(CHANGED);
        }
        let meta = information(&handle(&path, true).map_err(|_| CHANGED)?)?;
        if meta.dwVolumeSerialNumber != serial || stamp(&meta).number != root {
            return Err(CHANGED);
        }
        Ok(())
    };
    validate()?;
    volume_query()?;
    let volume = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .open(format!(r"\\.\{}:", drive as char))
        .map_err(|_| UNAVAILABLE)?;
    let mut input = [0u32; 8];
    // Names, data-stream allocation and basic times. No extents, file
    // data, security descriptors, or arbitrary device control requests.
    input[1] = 0x36 | 1;
    let mut buf = vec![0u8; PAGE];
    let mut received = false;
    loop {
        let mut bytes = 0;
        let (ok, error) = unsafe {
            let ok = DeviceIoControl(
                volume.as_raw_handle(),
                QUERY_LAYOUT,
                input.as_ptr().cast(),
                32,
                buf.as_mut_ptr().cast(),
                PAGE as u32,
                &mut bytes,
                null_mut(),
            );
            (ok != 0, GetLastError())
        };
        if !ok && matches!(error, ERROR_NO_MORE_FILES | ERROR_HANDLE_EOF) || ok && bytes == 0 {
            break;
        }
        if (!ok && error != ERROR_MORE_DATA) || !(16..=PAGE).contains(&(bytes as usize)) {
            return Err(UNAVAILABLE);
        }
        if u32_at(&buf, 0)? == 0 {
            break;
        }
        pipe.write_all(&bytes.to_le_bytes())
            .and_then(|()| pipe.write_all(&buf[..bytes as usize]))
            .map_err(|_| LOST)?;
        received = true;
        input[1] = 0x36;
    }
    if !received {
        return Err(UNAVAILABLE);
    }
    validate()?;
    pipe.write_all(&0u32.to_le_bytes()).map_err(|_| LOST)
}
pub(crate) fn worker() -> Result<()> {
    let mut args = std::env::args_os().skip(2);
    let pid = args
        .next()
        .and_then(|v| v.to_str()?.parse().ok())
        .ok_or(START)?;
    let nonce = args
        .next()
        .and_then(|v| v.into_string().ok())
        .ok_or(START)?;
    if cfg!(test) || args.next().is_some() || pid == std::process::id() {
        return Err(START);
    }
    let mut pipe = client(pid, &nonce)?;
    let mut request = [0; 13];
    pipe.read_exact(&mut request).map_err(|_| LOST)?;
    let r = stream(&mut pipe, &request);
    if r.is_err() {
        let _ = pipe.write_all(&u32::MAX.to_le_bytes());
    }
    r
}
#[cfg(test)]
#[test]
fn local_layout_channel_checks_caller_and_exchanges_only_the_fixture() {
    let nonce = crate::todo::draft::id().unwrap();
    let pid = std::process::id();
    assert!(name(0, &nonce).is_err() && name(pid, "bad/name").is_err());
    let mut rx = server(pid, &nonce).unwrap();
    let child = std::thread::spawn(move || {
        let mut tx = client(pid, &nonce).unwrap();
        let mut req = [0; 1];
        tx.read_exact(&mut req).unwrap();
        assert_eq!(req, [7]);
        tx.write_all(b"fixture").unwrap();
    });
    accept(&rx, pid, &Work::new(0)).unwrap();
    rx.write_all(&[7]).unwrap();
    let mut payload = [0; 7];
    rx.read_exact(&mut payload).unwrap();
    assert_eq!(&payload, b"fixture");
    child.join().unwrap();
}
