// SPDX-License-Identifier: GPL-3.0-only
//! Mori itself is statically linked. Only the optional OCR and translation
//! engines load the VC++ runtime. Check them before an interactive start.
use std::ptr::{null, null_mut};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::FreeLibrary,
        Globalization::GetUserDefaultUILanguage,
        Storage::FileSystem::{GetFileVersionInfoW, VerQueryValueW, VS_FIXEDFILEINFO},
        System::{
            LibraryLoader::{LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32},
            SystemInformation::GetSystemDirectoryW,
        },
        UI::{Shell::ShellExecuteW, WindowsAndMessaging::*},
    },
};

fn minimum() -> Option<u64> {
    let mut parts = [0u16; 4];
    for (i, v) in option_env!("MORI_VC_MIN").unwrap_or("14.44.35207").split('.').enumerate() {
        *parts.get_mut(i)? = v.parse().ok()?;
    }
    Some(parts.iter().fold(0, |n, v| (n << 16) | u64::from(*v)))
}

fn ready() -> bool {
    let Some(min) = minimum() else { return false };
    let mut path = vec![0u16; 32768];
    let mut data = vec![0u32; 16384];
    unsafe {
        let n = GetSystemDirectoryW(path.as_mut_ptr(), path.len() as u32) as usize;
        if n == 0 || n >= path.len() { return false; }
        for dll in ["msvcp140.dll", "msvcp140_1.dll", "vcruntime140.dll", "vcruntime140_1.dll"] {
            path.truncate(n);
            path.push(b'\\' as u16);
            path.extend(dll.encode_utf16().chain([0]));
            let mut fixed = null_mut();
            let mut size = 0;
            if GetFileVersionInfoW(path.as_ptr(), 0, (data.len() * 4) as u32, data.as_mut_ptr().cast()) == 0
                || VerQueryValueW(data.as_ptr().cast(), w!("\\"), &mut fixed, &mut size) == 0
                || fixed.is_null() || (size as usize) < std::mem::size_of::<VS_FIXEDFILEINFO>()
            { return false; }
            let info = fixed.cast::<VS_FIXEDFILEINFO>().read_unaligned();
            let version = (u64::from(info.dwFileVersionMS) << 32) | u64::from(info.dwFileVersionLS);
            if info.dwSignature != 0xfeef04bd || version < min { return false; }
            let handle = LoadLibraryExW(path.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
            if handle.is_null() { return false; }
            FreeLibrary(handle);
        }
    }
    true
}

fn message(zh: &str, en: &str, flags: u32) -> i32 {
    let text = if unsafe { GetUserDefaultUILanguage() } & 0x3ff == 4 { zh } else { en };
    let words = text.encode_utf16().chain([0]).collect::<Vec<_>>();
    unsafe { MessageBoxW(null_mut(), words.as_ptr(), w!("Mori"), flags) }
}

// Background launches and worker processes must never show installation UI.
pub fn startup() -> Option<u8> {
    let mut args = std::env::args_os().skip(1);
    if let Some(arg) = args.next() {
        return (arg == "--check-runtime").then(|| if ready() { 0 } else { 2 });
    }
    if cfg!(debug_assertions) { return None; }
    if !std::env::current_exe().is_ok_and(|p| p.with_file_name("onnxruntime.dll").is_file()) {
        message("请完整解压 Mori 压缩包，再打开文件夹里的 Mori.exe。",
                "Extract the entire Mori ZIP, then open Mori.exe.", MB_ICONWARNING);
        return Some(3);
    }
    if !ready() && message(
        "截图识字和本地翻译需要 Microsoft Visual C++ x64 运行库。\n现在从微软官网下载吗？选「否」可先使用其他功能。",
        "OCR and local translation need the Microsoft Visual C++ x64 runtime.\nDownload it from Microsoft? Choose No to use the other tools now.",
        MB_YESNO | MB_ICONINFORMATION) == IDYES {
        let result = unsafe {
            ShellExecuteW(null_mut(), w!("open"), w!("https://aka.ms/vc14/vc_redist.x64.exe"),
                         null(), null(), SW_SHOWNORMAL)
        };
        if result as isize <= 32 {
            message("请在浏览器中打开 https://aka.ms/vc14/vc_redist.x64.exe 安装运行库。",
                    "Open https://aka.ms/vc14/vc_redist.x64.exe to install the runtime.", MB_ICONWARNING);
        } else {
            while !ready() && message(
                "安装后点「重试」检查运行库，或点「取消」先打开 Mori。",
                "Choose Retry after installation or Cancel to open Mori now.",
                MB_RETRYCANCEL | MB_ICONINFORMATION) == IDRETRY {}
        }
    }
    None
}
