use super::{path16, scan, trusted, Result, Work, EXE, INSTANCE};
use crate::data::wide;
use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    os::windows::{ffi::OsStringExt, fs::OpenOptionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    System::{Com::*, Registry::*, Threading::*},
    UI::{Shell::*, WindowsAndMessaging::SW_HIDE},
};

pub const SETUP: &str = "--setup-file-search";
const VERSION: &str = "1.4.1.1032";
const SERVICE: &str = r"SYSTEM\CurrentControlSet\Services\Everything (Mori.FileSearch)";
const BAD: &str = "内置搜索组件缺失或损坏，请修复 Mori 安装。";
const FAIL: &str = "搜索组件未能启用，请重试。";
const CONFLICT: &str = "同名搜索服务的路径不匹配，已保留原服务。";

pub(super) fn registry(root: HKEY, sub: &str, name: &str) -> std::result::Result<PathBuf, u32> {
    let mut buf = [0u16; 4096];
    let mut n = std::mem::size_of_val(&buf) as u32;
    let result = unsafe {
        RegGetValueW(
            root,
            wide(sub).as_ptr(),
            wide(name).as_ptr(),
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut n,
        )
    };
    if result != ERROR_SUCCESS {
        return Err(result);
    }
    let words = &buf[..n as usize / 2];
    let s = words.strip_suffix(&[0]).unwrap_or(words);
    if s.is_empty() || s.contains(&0) {
        return Err(ERROR_INVALID_DATA);
    }
    Ok(OsString::from_wide(s).into())
}

fn own(raw: &Path, exe: &Path) -> bool {
    let (Some(cmd), Some(path)) = (raw.to_str(), exe.to_str()) else {
        return false;
    };
    [INSTANCE.to_string(), format!("\"{INSTANCE}\"")]
        .into_iter()
        .any(|id| {
            cmd.eq_ignore_ascii_case(&format!("\"{path}\" -instance {id} -svc"))
                || cmd.eq_ignore_ascii_case(&format!("\"{path}\" -svc -instance {id}"))
        })
}

fn directory(create: bool) -> Result<PathBuf> {
    let mut dir = super::super::super::disk::system_folder(FOLDERID_ProgramFiles).ok_or(FAIL)?;
    trusted::protected(&dir)?;
    for name in ["Mori", "SearchRuntime", VERSION] {
        dir.push(name);
        if !dir.try_exists().map_err(|_| FAIL)? {
            if !create {
                continue;
            }
            fs::create_dir(&dir).map_err(|_| FAIL)?;
        }
        if !dir.is_dir() {
            return Err(BAD);
        }
        trusted::protected(&dir)?;
    }
    Ok(dir)
}
fn registration() -> Result<Option<PathBuf>> {
    let mut key = null_mut();
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            wide(SERVICE).as_ptr(),
            0,
            KEY_QUERY_VALUE,
            &mut key,
        )
    };
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if status != ERROR_SUCCESS {
        return Err(FAIL);
    }
    let result = registry(key, "", "ImagePath");
    unsafe {
        RegCloseKey(key);
    }
    result.map(Some).map_err(|_| CONFLICT)
}
pub(super) fn managed() -> Result<Option<(PathBuf, File)>> {
    let Some(raw) = registration()? else {
        return Ok(None);
    };
    let exe = directory(false)?.join(EXE);
    if !own(&raw, &exe) {
        return Err(CONFLICT);
    }
    if !exe.try_exists().map_err(|_| BAD)? {
        return Ok(None);
    }
    trusted::protected(&exe)?;
    let guard = trusted::verified(&exe).ok_or(BAD)?;
    Ok(Some((exe, guard)))
}
fn source() -> Result<(PathBuf, File)> {
    let host = std::env::current_exe().map_err(|_| BAD)?;
    let src = host.parent().ok_or(BAD)?.join("FileSearch").join(EXE);
    Ok((host, trusted::verified(&src).ok_or(BAD)?))
}
pub(super) fn bundled() -> bool {
    source().is_ok()
}

// Do not overwrite an interrupted activation or replace an existing payload.
fn install_file(mut src: File, to: &Path) -> Result<()> {
    use std::io;
    match OpenOptions::new()
        .create_new(true)
        .write(true)
        .share_mode(0)
        .open(to)
    {
        Ok(mut out) => {
            io::copy(&mut src, &mut out).map_err(|_| FAIL)?;
            out.sync_all().map_err(|_| FAIL)?;
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        _ => return Err(FAIL),
    }
    trusted::protected(to)
}

pub fn setup() -> Result<()> {
    if cfg!(test) || unsafe { IsUserAnAdmin() } == 0 {
        return Err(FAIL);
    }
    let (host, executable) = source()?;
    if managed()?.is_some() {
        return Ok(());
    }
    let dest = directory(true)?;
    let exe = dest.join(EXE);
    let license = host
        .parent()
        .ok_or(BAD)?
        .join("FileSearch")
        .join("License.txt");
    let notice = trusted::reader(&license, 1 << 20).ok_or(BAD)?;
    install_file(executable, &exe)?;
    let _guard = trusted::verified(&exe).ok_or(BAD)?;
    install_file(notice, &dest.join("License.txt"))?;
    if managed()?.is_some() {
        return Ok(());
    }
    let mut child = Command::new(&exe)
        .current_dir(&dest)
        .args(["-instance", INSTANCE, "-install-service"])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|_| FAIL)?;
    let until = Instant::now() + Duration::from_secs(30);
    while Instant::now() < until {
        if let Some(status) = child.try_wait().map_err(|_| FAIL)? {
            return (status.success() && managed()?.is_some())
                .then_some(())
                .ok_or(FAIL);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(FAIL)
}

pub(super) fn enable(work: &Work) -> Result<()> {
    if cfg!(test) || !work.checkpoint() {
        return Err(FAIL);
    }
    if managed()?.is_some() {
        return Ok(());
    }
    let (host, _guard) = source()?;
    if !scan::plain_path(&host) || !work.checkpoint() {
        return Err(FAIL);
    }
    let path = path16(&host);
    let cwd = path16(host.parent().ok_or(FAIL)?);
    let verb = wide("runas");
    let args = wide(SETUP);
    unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of_val(&info) as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI;
        info.hwnd = work.hwnd as HWND;
        info.lpVerb = verb.as_ptr();
        info.lpFile = path.as_ptr();
        info.lpDirectory = cwd.as_ptr();
        info.lpParameters = args.as_ptr();
        info.nShow = SW_HIDE;
        if CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) < 0 {
            return Err(FAIL);
        }
        let ok = ShellExecuteExW(&mut info);
        let error = GetLastError();
        CoUninitialize();
        if ok == 0 || info.hProcess.is_null() {
            return Err(if error == ERROR_CANCELLED {
                "已取消启用文件搜索。"
            } else {
                FAIL
            });
        }
        let mut status = 1;
        while work.checkpoint() {
            match WaitForSingleObject(info.hProcess, 200) {
                WAIT_TIMEOUT => continue,
                WAIT_OBJECT_0 => {
                    GetExitCodeProcess(info.hProcess, &mut status);
                }
                _ => {}
            }
            break;
        }
        CloseHandle(info.hProcess);
        if status != 0 || !work.checkpoint() || managed()?.is_none() {
            return Err(FAIL);
        }
    }
    Ok(())
}

#[test]
fn exact_service_registration_never_accepts_user_supplied_arguments() {
    let exe = Path::new(r"C:\Program Files\Mori\SearchRuntime\1.4.1.1032\Everything.exe");
    let raw = format!("\"{}\" -instance \"Mori.FileSearch\" -svc", exe.display());
    assert!(own(Path::new(&raw), exe));
    assert!(own(
        Path::new(&format!(
            "\"{}\" -svc -instance Mori.FileSearch",
            exe.display()
        )),
        exe
    ));
    for bad in [
        format!("{raw} -config abc"),
        raw.replace("-svc", "-startup"),
        raw.replace("1.4.1.1032", "1.4.1.1031"),
        raw.replace("Mori.FileSearch", "Other"),
    ] {
        assert!(!own(Path::new(&bad), exe));
    }
    assert!(setup().is_err());
    assert!(enable(&Work::default()).is_err());
}
