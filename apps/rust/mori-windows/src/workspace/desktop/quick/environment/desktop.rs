use super::*;
use crate::data::wide;
use std::{
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    Storage::Packaging::Appx::GetApplicationUserModelId,
    System::Threading::*,
    UI::WindowsAndMessaging::*,
};
#[derive(Clone)]
pub(super) struct Live {
    pub hwnd: usize,
    pub pid: u32,
    pub exe: String,
    pub app_id: String,
    pub caption: String,
    pub folder: String,
    pub bounds: Bounds,
}
pub(super) fn explorer(exe: &str) -> bool {
    exe.rsplit('\\')
        .next()
        .is_some_and(|v| v.eq_ignore_ascii_case("explorer.exe"))
}
pub(super) fn allowed(exe: &str) -> bool {
    let b = exe.as_bytes();
    if !(4..32768).contains(&b.len())
        || !b[0].is_ascii_alphabetic()
        || &b[1..3] != b":\\"
        || exe[2..].contains([':', '/', '\0', '"'])
        || exe.split('\\').any(|s| s == "." || s == "..")
    {
        return false;
    }
    let name = exe.rsplit('\\').next().unwrap_or("").to_ascii_lowercase();
    name.ends_with(".exe")
        && !matches!(
            name.as_str(),
            "mori.exe"
                | "shellexperiencehost.exe"
                | "startmenuexperiencehost.exe"
                | "searchhost.exe"
                | "textinputhost.exe"
                | "lockapp.exe"
                | "systemsettings.exe"
                | "screenclippinghost.exe"
                | "runtimebroker.exe"
                | "applicationframehost.exe"
                | "sihost.exe"
                | "dllhost.exe"
                | "rundll32.exe"
                | "conhost.exe"
                | "msiexec.exe"
                | "openwith.exe"
                | "taskhostw.exe"
                | "werfault.exe"
                | "msedgewebview2.exe"
        )
}
unsafe fn monitor(m: HMONITOR) -> Option<(String, RECT, i32, i32)> {
    let mut info: MONITORINFOEXW = zeroed();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(m, &mut info.monitorInfo) == 0 {
        return None;
    }
    let area = info.monitorInfo.rcWork;
    let (w, h) = (area.right - area.left, area.bottom - area.top);
    let len = info
        .szDevice
        .iter()
        .position(|c| *c == 0)
        .unwrap_or(info.szDevice.len());
    (w > 0 && h > 0).then(|| {
        (
            String::from_utf16_lossy(&info.szDevice[..len]),
            info.monitorInfo.rcMonitor,
            w,
            h,
        )
    })
}
unsafe fn placement(hwnd: HWND) -> Option<WINDOWPLACEMENT> {
    let mut wp: WINDOWPLACEMENT = zeroed();
    wp.length = size_of::<WINDOWPLACEMENT>() as u32;
    (GetWindowPlacement(hwnd, &mut wp) != 0 && wp.showCmd != 0).then_some(wp)
}
unsafe fn inspect(hwnd: HWND) -> Option<Live> {
    if IsWindowVisible(hwnd) == 0
        || !GetWindow(hwnd, GW_OWNER).is_null()
        || GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0
    {
        return None;
    }
    let mut cloaked = 0u32;
    if DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED as u32,
        (&mut cloaked as *mut u32).cast(),
        4,
    ) >= 0
        && cloaked != 0
    {
        return None;
    }
    let mut title = [0; 512];
    let len = GetWindowTextW(hwnd, title.as_mut_ptr(), 512);
    if len <= 0 {
        return None;
    }
    let caption = String::from_utf16_lossy(&title[..len as usize]);
    let mut cls = [0; 100];
    let n = GetClassNameW(hwnd, cls.as_mut_ptr(), 100);
    let class = String::from_utf16_lossy(&cls[..n as usize]);
    if matches!(
        class.as_str(),
        "Progman"
            | "WorkerW"
            | "#32770"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "Windows.UI.Core.CoreWindow"
            | "tooltips_class32"
    ) {
        return None;
    }
    let app = if class == "ApplicationFrameWindow" {
        FindWindowExW(
            hwnd,
            null_mut(),
            wide("Windows.UI.Core.CoreWindow").as_ptr(),
            null(),
        )
    } else {
        hwnd
    };
    let (mut pid, mut owner) = (0, 0);
    if app.is_null()
        || GetWindowThreadProcessId(app, &mut pid) == 0
        || pid == std::process::id()
        || GetWindowThreadProcessId(hwnd, &mut owner) == 0
    {
        return None;
    }
    let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if handle.is_null() {
        return None;
    }
    let mut path = vec![0; 32768];
    let mut n = path.len() as u32;
    let found = QueryFullProcessImageNameW(handle, 0, path.as_mut_ptr(), &mut n) != 0;
    let exe = if found {
        String::from_utf16(&path[..n as usize]).ok()
    } else {
        None
    };
    let mut app_id = String::new();
    if exe
        .as_ref()
        .is_some_and(|s| s.to_ascii_lowercase().contains("\\windowsapps\\"))
    {
        let mut id = [0; 512];
        let mut len = id.len() as u32;
        if GetApplicationUserModelId(handle, &mut len, id.as_mut_ptr()) == 0 && len > 1 {
            app_id = String::from_utf16_lossy(&id[..len as usize - 1])
        }
    }
    CloseHandle(handle);
    let exe = exe?;
    if !allowed(&exe)
        || explorer(&exe) && !matches!(class.as_str(), "CabinetWClass" | "ExploreWClass")
        || browser::root(&exe).is_some()
            && (browser::private(&caption) || !class.starts_with("Chrome_WidgetWin"))
    {
        return None;
    }
    let r = placement(hwnd)?.rcNormalPosition;
    let (display, b, work_width, work_height) =
        monitor(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST))?;
    if r.right - r.left < 60 || r.bottom - r.top < 36 {
        return None;
    }
    let bounds = Bounds {
        display,
        left: r.left - b.left,
        top: r.top - b.top,
        width: r.right - r.left,
        height: r.bottom - r.top,
        work_width,
        work_height,
        state: if IsIconic(hwnd) != 0 {
            2
        } else if IsZoomed(hwnd) != 0 {
            3
        } else {
            1
        },
    };
    Some(Live {
        hwnd: hwnd as usize,
        pid: owner,
        exe,
        app_id,
        caption,
        folder: String::new(),
        bounds,
    })
}
// Recheck only the original browser before handing it another batch.
// Re-enumerating every application for each group of tabs is unnecessary.
pub(super) fn current_browser(window: &Live) -> Option<Live> {
    if cfg!(test) {
        return None;
    }
    let live = unsafe { inspect(window.hwnd as HWND) }?;
    (live.pid == window.pid
        && live.exe.eq_ignore_ascii_case(&window.exe)
        && !browser::private(&live.caption))
    .then_some(live)
}
pub(super) fn open(folders: bool) -> Vec<Live> {
    unsafe extern "system" fn visit(hwnd: HWND, data: isize) -> i32 {
        let rows = &mut *(data as *mut Vec<Live>);
        if let Some(item) = inspect(hwnd) {
            rows.push(item)
        }
        (rows.len() < 128) as i32
    }
    let mut windows: Vec<Live> = vec![];
    if cfg!(test) {
        return windows;
    }
    unsafe {
        EnumWindows(Some(visit), (&mut windows as *mut Vec<Live>) as isize);
    }
    if folders && windows.iter().any(|v| explorer(&v.exe)) {
        let paths = store::island::recent::explorer(128);
        for item in windows.iter_mut().filter(|v| explorer(&v.exe)) {
            if let Some((_, p)) = paths.iter().find(|(hwnd, _)| *hwnd == item.hwnd) {
                item.folder = p.to_string_lossy().into_owned()
            }
        }
    }
    windows
}
pub(super) fn capture(live: &dyn Fn() -> bool) -> Vec<Window> {
    let mut sessions = BTreeMap::new();
    let mut names = BTreeMap::new();
    let mut result = vec![];
    for item in open(true) {
        if !live() {
            break;
        }
        let web = browser::root(&item.exe).and_then(|dir| {
            let frames = sessions
                .entry(dir)
                .or_insert_with(|| browser::read(dir, live));
            browser::take(frames, &item.caption)
        });
        let name = names
            .entry(item.exe.clone())
            .or_insert_with(|| {
                if explorer(&item.exe) {
                    return "文件资源管理器".to_owned();
                }
                mori_island::file_description(&item.exe.encode_utf16().collect::<Vec<_>>())
                    .map(|n| String::from_utf16_lossy(&n))
                    .filter(|s| {
                        !s.trim().is_empty()
                            && s.chars().count() <= 64
                            && !s.starts_with("Microsoft® Windows")
                    })
                    .unwrap_or_else(|| {
                        Path::new(&item.exe)
                            .file_stem()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned()
                    })
            })
            .clone();
        let mut w = Window {
            name,
            exe: item.exe,
            app_id: item.app_id,
            folder: item.folder,
            bounds: item.bounds,
            ..Default::default()
        };
        if let Some(frame) = web {
            w.profile = frame.profile;
            w.pages = frame.pages;
            w.active = frame.active
        }
        result.push(w)
    }
    result
}
pub(super) fn fit(b: &Bounds, w: i32, h: i32) -> (i32, i32, i32, i32) {
    let scale = |n: i32, old: i32, size: i32| {
        (n as f64 * size as f64 / old.max(1) as f64).round_ties_even() as i32
    };
    let width = scale(b.width, b.work_width, w).clamp(160.min(w), w);
    let height = scale(b.height, b.work_height, h).clamp(96.min(h), h);
    (
        scale(b.left, b.work_width, w).clamp(0, w - width),
        scale(b.top, b.work_height, h).clamp(0, h - height),
        width,
        height,
    )
}
pub(super) fn place(window: &Live, b: &Bounds) -> bool {
    unsafe extern "system" fn find(m: HMONITOR, _: HDC, _: *mut RECT, data: isize) -> i32 {
        let (display, target) = &mut *(data as *mut (&str, HMONITOR));
        if monitor(m).is_some_and(|v| v.0 == *display) {
            *target = m;
            return 0;
        }
        1
    }
    if cfg!(test) {
        return false;
    }
    unsafe {
        let hwnd = window.hwnd as HWND;
        let mut pid = 0;
        if GetWindowThreadProcessId(hwnd, &mut pid) == 0
            || pid != window.pid
            || IsWindowVisible(hwnd) == 0
        {
            return false;
        }
        let mut key = (
            b.display.as_str(),
            MonitorFromWindow(null_mut(), MONITOR_DEFAULTTOPRIMARY),
        );
        EnumDisplayMonitors(
            null_mut(),
            null(),
            Some(find),
            (&mut key as *mut (&str, HMONITOR)) as isize,
        );
        let Some((display, screen, w, h)) = monitor(key.1) else {
            return false;
        };
        let Some(mut wp) = placement(hwnd) else {
            return false;
        };
        let (x, y, width, height) = fit(b, w, h);
        let (left, top) = (screen.left + x, screen.top + y);
        // SetWindowPlacement on a maximized window may bring it forward.
        // Leave an already restored window exactly as the user left it.
        let state = if IsIconic(hwnd) != 0 {
            2
        } else if IsZoomed(hwnd) != 0 {
            3
        } else {
            1
        };
        let old = wp.rcNormalPosition;
        if state == b.state
            && window.bounds.display.eq_ignore_ascii_case(&display)
            && old.left.abs_diff(left) <= 1
            && old.top.abs_diff(top) <= 1
            && old.right.abs_diff(left + width) <= 1
            && old.bottom.abs_diff(top + height) <= 1
        {
            return true;
        }
        wp.rcNormalPosition = RECT {
            left,
            top,
            right: left + width,
            bottom: top + height,
        };
        wp.flags = WPF_ASYNCWINDOWPLACEMENT;
        wp.showCmd = match b.state {
            2 => SW_SHOWMINNOACTIVE,
            3 => SW_SHOWMAXIMIZED,
            _ => SW_SHOWNOACTIVATE,
        } as u32;
        SetWindowPlacement(hwnd, &wp) != 0
    }
}
pub(super) fn shortcut(work: &Work) -> Fallible<()> {
    use windows::{
        core::{Interface, PCWSTR},
        Win32::{
            System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER},
            UI::Shell::{IShellLinkW, ShellLink},
        },
    };
    const FAIL: &str = "无法创建工作环境快捷方式。";
    if cfg!(test) || !valid_id(&work.id) {
        return Err(FAIL);
    }
    let folder = disk::known_folder(1).ok_or(FAIL)?;
    let name = work
        .name
        .replace(['<', '>', ':', '"', '/', '\\', '|', '?', '*'], "");
    let path = folder.join(format!("Mori · {name}.lnk"));
    if path.exists() {
        return Err("桌面已有同名快捷方式，未覆盖。");
    }
    let exe = std::env::current_exe().map_err(|_| FAIL)?;
    let tmp = folder.join(format!(".mori-{}.lnk", draft::id().ok_or(FAIL)?));
    let _com = link::gallery::Apartment::new();
    let result = (|| unsafe {
        let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        shell.SetPath(PCWSTR(wide(&exe.to_string_lossy()).as_ptr()))?;
        shell.SetArguments(PCWSTR(
            wide(&format!("--open-environment {}", work.id)).as_ptr(),
        ))?;
        shell.SetDescription(PCWSTR(wide("Mori · 打开工作环境").as_ptr()))?;
        let save: IPersistFile = shell.cast()?;
        save.Save(PCWSTR(wide(&tmp.to_string_lossy()).as_ptr()), true)
    })();
    if result.is_err()
        || unsafe {
            windows_sys::Win32::Storage::FileSystem::MoveFileW(
                wide(&tmp.to_string_lossy()).as_ptr(),
                wide(&path.to_string_lossy()).as_ptr(),
            )
        } == 0
    {
        let _ = fs::remove_file(tmp);
        return Err(FAIL);
    }
    Ok(())
}
