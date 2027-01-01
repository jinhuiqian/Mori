//! Window creation, native panel surfaces, Explorer docking and focus policy.
//! Flutter and the desktop controller keep their original DPI awareness.
mod frames;
mod popup;
use std::{
    ffi::c_void,
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
    sync::OnceLock,
};
use windows_sys::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{HWND, RECT},
        Graphics::{
            Dwm::{DwmSetWindowAttribute, DWMWA_TRANSITIONS_FORCEDISABLED},
            Gdi::{CreateRoundRectRgn, DeleteObject, SetWindowRgn},
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK, WINEVENTPROC},
            HiDpi::{
                GetWindowDpiAwarenessContext, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT,
            },
            Shell::{SetWindowSubclass, SUBCLASSPROC},
            WindowsAndMessaging::*,
        },
    },
};

#[repr(C)]
pub struct Classes {
    main: PCWSTR,
    dock: PCWSTR,
    panel: PCWSTR,
    surface: PCWSTR,
    primary: WNDPROC,
    docked: WNDPROC,
    tools: WNDPROC,
}
const _: () = assert!(size_of::<Classes>() == 56);
fn register(classes: &Classes) -> bool {
    static REGISTERED: OnceLock<bool> = OnceLock::new();
    *REGISTERED.get_or_init(|| unsafe {
        let mut wc: WNDCLASSW = zeroed();
        wc.hInstance = GetModuleHandleW(null());
        wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        let plain: WNDPROC = Some(DefWindowProcW);
        for (name, proc) in [
            (classes.main, classes.primary),
            (classes.dock, classes.docked),
            (classes.panel, classes.tools),
            (classes.surface, plain),
        ] {
            wc.lpszClassName = name;
            wc.lpfnWndProc = proc;
            if RegisterClassW(&wc) == 0 {
                return false;
            }
        }
        true
    })
}
fn window(class: PCWSTR, title: PCWSTR, ex: u32, style: u32, context: *const c_void) -> HWND {
    unsafe {
        CreateWindowExW(
            ex,
            class,
            title,
            style,
            0,
            0,
            1,
            1,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            context,
        )
    }
}
/// # Safety
/// Called on the host message thread. Procedure addresses stay valid for
/// the process lifetime. context outlives the corresponding HWND.
#[no_mangle]
pub unsafe extern "C" fn mori_island_host_window(
    classes: &Classes,
    context: *const c_void,
    timer: usize,
) -> HWND {
    if context.is_null() || !register(classes) {
        return null_mut();
    }
    let hwnd = window(
        classes.main,
        w!("Mori 灵动岛"),
        WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
        WS_POPUP,
        context,
    );
    if hwnd.is_null() {
        return null_mut();
    }
    unsafe {
        if SetTimer(hwnd, timer, 150, None) == 0 {
            DestroyWindow(hwnd);
            return null_mut();
        }
        // Avoid a second DWM transition on top of the custom capsule animation.
        let disabled = 1i32;
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_TRANSITIONS_FORCEDISABLED as u32,
            std::ptr::addr_of!(disabled).cast(),
            size_of::<i32>() as u32,
        );
    }
    hwnd
}

struct DpiRestore(DPI_AWARENESS_CONTEXT);
impl Drop for DpiRestore {
    fn drop(&mut self) {
        unsafe {
            SetThreadDpiAwarenessContext(self.0);
        }
    }
}
/// # Safety
/// The caller has registered class and retains the window procedure context.
#[no_mangle]
pub unsafe extern "C" fn mori_island_dock_window(
    class: PCWSTR,
    bar: HWND,
    context: *const c_void,
) -> HWND {
    if bar.is_null() {
        return null_mut();
    }
    let old = unsafe { SetThreadDpiAwarenessContext(GetWindowDpiAwarenessContext(bar)) };
    if old.is_null() {
        return null_mut();
    }
    let _restore = DpiRestore(old);
    let face = window(
        class,
        w!("Mori 灵动岛"),
        WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
        WS_POPUP,
        context,
    );
    if face.is_null() {
        return null_mut();
    }
    unsafe {
        SetWindowLongPtrW(face, GWL_STYLE, (WS_CHILD | WS_CLIPSIBLINGS) as isize);
        SetParent(face, bar);
        if GetParent(face) != bar {
            DestroyWindow(face);
            return null_mut();
        }
    }
    face
}
/// # Safety
/// class names a registered, nonactivating island surface.
#[no_mangle]
pub unsafe extern "C" fn mori_island_surface_window(class: PCWSTR) -> HWND {
    window(
        class,
        w!(""),
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT,
        WS_POPUP,
        null(),
    )
}
/// # Safety
/// Inputs and output slots are valid for this UI-thread creation. The input
/// host is distinct from the animated surface so it can hide on dismissal
/// without cutting off the closing frames. Real buttons remain accessible.
#[no_mangle]
pub unsafe extern "C" fn mori_island_tools_window(
    class: PCWSTR,
    surface: PCWSTR,
    context: *const c_void,
    subclass: SUBCLASSPROC,
    host: *mut HWND,
    art: *mut HWND,
    buttons: *mut HWND,
    count: usize,
) -> bool {
    if host.is_null() || art.is_null() || buttons.is_null() || count == 0 || count > 256 {
        return false;
    }
    let panel = window(
        class,
        w!("Mori 工具"),
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED,
        WS_POPUP | WS_CLIPCHILDREN,
        context,
    );
    if panel.is_null() {
        return false;
    }
    unsafe {
        host.write(panel);
        SetLayeredWindowAttributes(panel, 0, 1, LWA_ALPHA);
        let canvas = mori_island_surface_window(surface);
        art.write(canvas);
        if !canvas.is_null() {
            let mut ready = true;
            for i in 0..count {
                let button = CreateWindowExW(
                    0,
                    w!("BUTTON"),
                    w!(""),
                    WS_CHILD | WS_TABSTOP,
                    0,
                    0,
                    1,
                    1,
                    panel,
                    (i + 1) as _,
                    GetModuleHandleW(null()),
                    null(),
                );
                buttons.add(i).write(button);
                if button.is_null() || SetWindowSubclass(button, subclass, 1, context as usize) == 0
                {
                    ready = false;
                    break;
                }
            }
            if ready {
                return true;
            }
            DestroyWindow(canvas);
            art.write(null_mut());
        }
        DestroyWindow(panel);
        host.write(null_mut());
        buttons.write_bytes(0, count);
    }
    false
}

#[repr(C)]
pub struct Hooks {
    handles: [HWINEVENTHOOK; 4],
}
/// # Safety
/// Both OS callback functions stay valid until all hooks have been removed.
#[no_mangle]
pub unsafe extern "C" fn mori_island_watch_shell(
    out: &mut Hooks,
    shell: WINEVENTPROC,
    moving: WINEVENTPROC,
) {
    let events = [
        (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, shell),
        (EVENT_OBJECT_REORDER, EVENT_OBJECT_REORDER, shell),
        (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND, shell),
        (EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND, moving),
    ];
    for (slot, (first, last, callback)) in out.handles.iter_mut().zip(events) {
        *slot = unsafe {
            SetWinEventHook(
                first,
                last,
                null_mut(),
                callback,
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        };
    }
}
#[no_mangle]
pub extern "C" fn mori_island_unwatch_shell(hooks: &mut Hooks) {
    for hook in &mut hooks.handles {
        if !hook.is_null() {
            unsafe {
                UnhookWinEvent(*hook);
            }
            *hook = null_mut();
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Button {
    window: HWND,
    rect: RECT,
}
/// # Safety
/// The caller passes a stack snapshot of the button layout, valid through
/// MoveWindow and any resulting synchronous accessibility notifications.
#[no_mangle]
pub unsafe extern "C" fn mori_island_position_tools(
    panel: HWND,
    art: HWND,
    frame: &RECT,
    diameter: i32,
    buttons: *const Button,
    count: usize,
    shown: usize,
) {
    if buttons.is_null() || shown > count || count > 256 {
        return;
    }
    let slots = unsafe { std::slice::from_raw_parts(buttons, count) };
    let width = frame.right - frame.left;
    let height = frame.bottom - frame.top;
    unsafe {
        for button in &slots[shown..] {
            ShowWindow(button.window, SW_HIDE);
        }
        let mask = CreateRoundRectRgn(0, 0, width + 1, height + diameter, diameter, diameter);
        if !mask.is_null() && SetWindowRgn(panel, mask, 0) == 0 {
            DeleteObject(mask);
        }
        for item in &slots[..shown] {
            let b = item.rect;
            MoveWindow(
                item.window,
                b.left,
                b.top,
                b.right - b.left,
                b.bottom - b.top,
                0,
            );
            ShowWindow(item.window, SW_SHOWNOACTIVATE);
        }
        SetWindowPos(
            panel,
            HWND_TOPMOST,
            frame.left,
            frame.top,
            width,
            height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        SetWindowPos(
            art,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        );
    }
}
