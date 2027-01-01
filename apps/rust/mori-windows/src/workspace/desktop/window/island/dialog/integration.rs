//! Real Windows common dialog in a second process on an unused desktop.
//! No upload, system input, user's documents or recent-file registration.
use super::*;
use std::path::Path;
use windows_sys::Win32::System::StationsAndDesktops::*;
thread_local! {pub(super) static TARGET:Cell<Option<HWND>>=const{Cell::new(None)};}
thread_local! {pub(super) static SHELL_PRESS:Cell<Option<bool>>=const{Cell::new(None)};}
const TITLE: &str = "Mori QA file picker";
const DRAFT_NAME: &str = "项目说明 初稿.txt";
const DEST: &str = "交付文件夹";
use windows::{
    core::{implement, Result as ComResult},
    Win32::UI::Shell::{
        IFileDialog, IFileDialogEvents, IFileDialogEvents_Impl, IShellItem, FDE_OVERWRITE_RESPONSE,
        FDE_SHAREVIOLATION_RESPONSE, SIGDN_FILESYSPATH,
    },
};
#[implement(IFileDialogEvents)]
struct Observe {
    save: bool,
    folder: bool,
}
#[allow(non_snake_case)]
impl IFileDialogEvents_Impl for Observe_Impl {
    fn OnFileOk(&self, dlg: Option<&IFileDialog>) -> ComResult<()> {
        unsafe {
            let file = dlg
                .unwrap()
                .GetResult()?
                .GetDisplayName(SIGDN_FILESYSPATH)?;
            let actual = file.to_string();
            windows::Win32::System::Com::CoTaskMemFree(Some(file.0.cast()));
            let matched = actual.ok().map(PathBuf::from)
                == std::env::current_dir()
                    .ok()
                    .map(|v| v.join(if self.folder { DEST } else { "材料 1.txt" }));
            println!("OnFileOk exact target={matched}");
            if matched {
                let _ = std::fs::write("receipt", b"selected");
            }
        }
        Ok(())
    }
    fn OnFolderChange(&self, dlg: Option<&IFileDialog>) -> ComResult<()> {
        if let Some(dlg) = dlg.filter(|_| self.save) {
            unsafe {
                if let Ok(path) = dlg
                    .GetFolder()
                    .and_then(|dir| dir.GetDisplayName(SIGDN_FILESYSPATH))
                {
                    let actual = path.to_string();
                    windows::Win32::System::Com::CoTaskMemFree(Some(path.0.cast()));
                    if actual.ok().map(PathBuf::from)
                        == std::env::current_dir().ok().map(|p| p.join(DEST))
                    {
                        let _ = std::fs::write("receipt", b"folder");
                    }
                }
            }
        }
        Ok(())
    }
    fn OnSelectionChange(&self, _: Option<&IFileDialog>) -> ComResult<()> {
        Ok(())
    }
    fn OnTypeChange(&self, _: Option<&IFileDialog>) -> ComResult<()> {
        Ok(())
    }
    fn OnFolderChanging(&self, _: Option<&IFileDialog>, _: Option<&IShellItem>) -> ComResult<()> {
        Ok(())
    }
    fn OnOverwrite(
        &self,
        _: Option<&IFileDialog>,
        _: Option<&IShellItem>,
    ) -> ComResult<FDE_OVERWRITE_RESPONSE> {
        Ok(FDE_OVERWRITE_RESPONSE(0))
    }
    fn OnShareViolation(
        &self,
        _: Option<&IFileDialog>,
        _: Option<&IShellItem>,
    ) -> ComResult<FDE_SHAREVIOLATION_RESPONSE> {
        Ok(FDE_SHAREVIOLATION_RESPONSE(0))
    }
}

#[test]
#[ignore = "only started by the private desktop dialog test"]
fn picker_peer() {
    use windows::core::{GUID, PCWSTR};
    use windows::Win32::{System::Com::*, UI::Shell::*};
    let dir = std::env::current_dir().unwrap();
    let name = dir.file_name().and_then(|s| s.to_str()).unwrap_or("");
    let Some(case) = name.strip_prefix("Mori-Dialog-") else {
        return;
    };
    assert_eq!(dir, std::env::temp_dir().join(name));
    let replace = case.starts_with("copy-");
    let save = case.starts_with("save-") || replace;
    let folder = case.starts_with("folder-");
    assert!(save || folder || case.starts_with("open-"));
    unsafe {
        let desk = GetThreadDesktop(windows_sys::Win32::System::Threading::GetCurrentThreadId());
        let mut buf = [0u16; 256];
        let mut n = 0;
        assert!(
            GetUserObjectInformationW(
                desk,
                UOI_NAME,
                buf.as_mut_ptr().cast(),
                size_of_val(&buf) as u32,
                &mut n
            ) != 0
        );
        assert_eq!(name, String::from_utf16_lossy(&buf[..n as usize / 2 - 1]));
        assert!(FindWindowW(windows_sys::core::w!("Shell_TrayWnd"), null()).is_null());
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
        let picker: IFileDialog = CoCreateInstance(
            if save {
                &FileSaveDialog
            } else {
                &FileOpenDialog
            },
            None,
            CLSCTX_INPROC_SERVER,
        )
        .unwrap();
        let guid = GUID::new().unwrap();
        picker.SetClientGuid(&guid).unwrap();
        let flags = FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST | FOS_NOCHANGEDIR | FOS_DONTADDTORECENT;
        picker
            .SetOptions(if folder {
                flags | FOS_PICKFOLDERS
            } else if save {
                flags
            } else {
                flags | FOS_FILEMUSTEXIST
            })
            .unwrap();
        if case.starts_with("open-panel-") {
            picker
                .SetFileTypes(&[Common::COMDLG_FILTERSPEC {
                    pszName: windows::core::w!("Text files (*.txt)"),
                    pszSpec: windows::core::w!("*.txt"),
                }])
                .unwrap();
        }
        if save {
            picker
                .SetFileName(PCWSTR(wide(DRAFT_NAME).as_ptr()))
                .unwrap();
        }
        let item: IShellItem =
            SHCreateItemFromParsingName(PCWSTR(wide(dir.to_str().unwrap()).as_ptr()), None)
                .unwrap();
        picker.SetFolder(&item).unwrap();
        picker.SetTitle(PCWSTR(wide(TITLE).as_ptr())).unwrap();
        if replace {
            let copy = super::super::super::save_copy::run(null_mut(), &dir, DRAFT_NAME, &picker)
                .unwrap()
                .unwrap();
            assert_eq!(copy.path(), dir.join(DRAFT_NAME));
            copy.write(b"new copy", || true).unwrap();
            let _ = picker.ClearClientData();
            drop(item);
            drop(picker);
            CoUninitialize();
            return;
        }
        let observe: IFileDialogEvents = Observe { save, folder }.into();
        let subscription = picker.Advise(&observe).unwrap();
        let owner = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            windows_sys::core::w!("STATIC"),
            null(),
            WS_POPUP | WS_VISIBLE,
            20,
            100,
            500,
            400,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        );
        assert!(!owner.is_null());
        let show_at = Instant::now();
        let result = picker.Show(windows::Win32::Foundation::HWND(owner));
        println!("IFileDialog::Show returned after {:?}", show_at.elapsed());
        if save {
            assert!(
                result.is_err(),
                "changing a folder must never confirm Save As"
            );
        } else {
            result.unwrap();
            let file = picker
                .GetResult()
                .unwrap()
                .GetDisplayName(SIGDN_FILESYSPATH)
                .unwrap();
            let actual = file.to_string().unwrap();
            CoTaskMemFree(Some(file.0.cast()));
            assert_eq!(
                Path::new(&actual),
                dir.join(if folder { DEST } else { "材料 1.txt" })
            );
        }
        picker.Unadvise(subscription).unwrap();
        drop(observe);
        let _ = picker.ClearClientData();
        drop(item);
        drop(picker);
        DestroyWindow(owner);
        CoUninitialize();
    }
}
#[test]
#[ignore = "private Windows file dialog, temporary local file only"]
fn select_into_real_file_dialog() {
    exercise_dialog("open")
}

#[test]
#[ignore = "private Save As dialog, navigation and cancellation only"]
fn save_as_preserves_the_filename_and_never_confirms() {
    exercise_dialog("save")
}

#[test]
#[ignore = "private Windows folder picker with an isolated directory"]
fn select_a_directory_in_a_real_folder_picker() {
    exercise_dialog("folder")
}

// Spawn on the private desktop from process creation. Changing just the
// test thread's desktop leaves Shell's worker threads on a different one.
struct ShellPeer {
    process: std::os::windows::io::OwnedHandle,
    id: u32,
}
impl ShellPeer {
    unsafe fn start(dir: &Path, name: &str) -> Self {
        use std::os::windows::io::FromRawHandle;
        use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::*};
        let exe = std::env::current_exe().unwrap();
        let file = wide(exe.to_str().unwrap());
        let mut cmd=wide(&format!("\"{}\" --ignored --exact workspace::desktop::window::island::dialog::integration::picker_peer --test-threads=1",exe.display()));
        let mut desktop = wide(name);
        let mut si: STARTUPINFOW = zeroed();
        si.cb = size_of::<STARTUPINFOW>() as u32;
        si.lpDesktop = desktop.as_mut_ptr();
        let mut pi: PROCESS_INFORMATION = zeroed();
        assert_ne!(
            CreateProcessW(
                file.as_ptr(),
                cmd.as_mut_ptr(),
                null(),
                null(),
                0,
                CREATE_NO_WINDOW,
                null(),
                wide(dir.to_str().unwrap()).as_ptr(),
                &si,
                &mut pi
            ),
            0,
            "{}",
            std::io::Error::last_os_error()
        );
        CloseHandle(pi.hThread);
        Self {
            process: std::os::windows::io::OwnedHandle::from_raw_handle(pi.hProcess),
            id: pi.dwProcessId,
        }
    }
    unsafe fn status(&self) -> Option<bool> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::Threading::*;
        let h = self.process.as_raw_handle();
        if WaitForSingleObject(h, 0) != 0 {
            return None;
        }
        let mut code = 0;
        Some(GetExitCodeProcess(h, &mut code) != 0 && code == 0)
    }
}
impl Drop for ShellPeer {
    fn drop(&mut self) {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::Threading::*;
        unsafe {
            let h = self.process.as_raw_handle();
            if self.status().is_none() {
                TerminateProcess(h, 1);
                WaitForSingleObject(h, 2000);
            }
        }
    }
}

#[test]
#[ignore = "private desktop, test-only file and receiver"]
fn picker_panel_click_reaches_an_external_windows_dialog() {
    let name = format!("Mori-Dialog-open-panel-{}", draft::id().unwrap());
    let dir = std::env::temp_dir().join(&name);
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("材料 1.txt"), b"test").unwrap();
    // Push the wanted text document below both the visible limit and an
    // intermediate trim. The native type dropdown should still recover it.
    use std::io::Write;
    for i in 0..130 {
        let mut other = std::fs::File::create(dir.join(format!("更新的文档{i}.pdf"))).unwrap();
        other.write_all(b"other").unwrap();
        other
            .set_modified(std::time::SystemTime::now() + Duration::from_secs(30))
            .unwrap();
    }
    let mut shortcuts = serde_json::to_vec(&[&dir]).unwrap();
    let sealed = crate::workspace::desktop::store::protect(&mut shortcuts, true).unwrap();
    std::fs::write(dir.join("picker-folders.bin"), sealed).unwrap();
    unsafe {
        let old = GetThreadDesktop(windows_sys::Win32::System::Threading::GetCurrentThreadId());
        let desk = CreateDesktopW(wide(&name).as_ptr(), null(), null(), 0, GENERIC_ALL, null());
        assert!(!desk.is_null() && SetThreadDesktop(desk) != 0);
        assert!(FindWindowW(windows_sys::core::w!("Shell_TrayWnd"), null()).is_null());
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        let win = super::super::super::create(dir.clone()).unwrap();
        let host = &*win.0;
        super::super::super::tests::receipt(host);
        let peer = ShellPeer::start(&dir, &name);
        let until = Instant::now() + Duration::from_secs(12);
        let (mut seen, mut placed, mut pressed) = (false, false, false);
        let folder = dir.join("项目资料");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("保留.txt"), b"original").unwrap();
        for i in 0..9 {
            std::fs::create_dir(folder.join(format!("版本{i}"))).unwrap();
        }
        let mut dropped = false;
        let mut opened = false;
        let mut offset = None;
        let done = loop {
            let mut msg: MSG = zeroed();
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if let Some(ok) = peer.status() {
                break ok;
            }
            if Instant::now() >= until {
                break false;
            }
            let w = FindWindowW(windows_sys::core::w!("#32770"), wide(TITLE).as_ptr());
            let mut pid = 0;
            if !w.is_null() && GetWindowThreadProcessId(w, &mut pid) != 0 && pid == peer.id {
                seen = true;
                TARGET.set(Some(w));
                host.boards();
                let board = FindWindowW(wide("Mori.Island.Workspace").as_ptr(), null());
                if !board.is_null() && IsWindowVisible(board) != 0 && !pressed {
                    if !placed {
                        let combo = GetDlgItem(w, 1136);
                        println!(
                            "file type list={}, style={}, txt hint={}",
                            class(combo, "ComboBox"),
                            GetWindowLongW(combo, GWL_STYLE) & 3,
                            read(combo).is_some_and(|v| v.contains("*.txt"))
                        );
                    }
                    placed = true;
                    let panel = child(board, "Mori.Rust.Shelf");
                    if !panel.is_null() {
                        UpdateWindow(panel);
                        if !dropped
                            && crate::shelf::native::picker_point(panel, "材料 1.txt", 1).is_some()
                        {
                            let d = Dialog::detect(w).unwrap();
                            // Simulate Explorer taking foreground on button-down.
                            // No system mouse movement or global input injection.
                            TARGET.set(Some(board));
                            SHELL_PRESS.set(Some(true));
                            host.boards();
                            assert!(IsWindowVisible(board) != 0);
                            assert!(
                                d.capture(74, false).is_none() && d.capture(75, true).is_none()
                            );
                            SHELL_PRESS.set(Some(false));
                            host.boards();
                            assert!(IsWindowVisible(board) != 0);
                            host.island.borrow_mut().fixture_shortcut(
                                &host.app.borrow(),
                                panel,
                                folder.clone(),
                            );
                            SHELL_PRESS.set(None);
                            TARGET.set(Some(w));
                            dropped = true;
                        }
                        if dropped && !opened {
                            if let Some((x, y)) =
                                crate::shelf::native::picker_directory(panel, "项目资料")
                            {
                                let pt = (x as u16 as isize) | ((y as u16 as isize) << 16);
                                SendMessageW(panel, WM_MOUSEMOVE, 0, pt);
                                SendMessageW(panel, WM_LBUTTONDOWN, 1, pt);
                                SendMessageW(panel, WM_LBUTTONUP, 0, pt);
                                opened = true;
                            }
                        }
                        if let Some((x, y)) =
                            crate::shelf::native::picker_point(panel, "材料 1.txt", 9)
                        {
                            if offset.is_none() {
                                let mut p = POINT { x: 72, y: 102 };
                                ClientToScreen(panel, &mut p);
                                let pt = (p.x as u16 as isize) | ((p.y as u16 as isize) << 16);
                                SendMessageW(
                                    panel,
                                    WM_MOUSEWHEEL,
                                    (-120i16 as u16 as usize) << 16,
                                    pt,
                                );
                                let position = crate::shelf::native::folder_positions(panel);
                                assert!(position.get(1).is_some_and(|n| *n > 0.));
                                offset = Some(position);
                                TARGET.set(Some(null_mut()));
                                host.boards();
                                assert_eq!(IsWindow(board), 0);
                                TARGET.set(Some(w));
                                continue;
                            }
                            assert_eq!(Some(crate::shelf::native::folder_positions(panel)), offset);
                            println!("nested folder and position restored: {offset:?}");
                            assert!(
                                Dialog::detect(w).is_some_and(|d| d.current() && d.mode == "open")
                            );
                            let lp = (x as u16 as isize) | ((y as u16 as isize) << 16);
                            SendMessageW(panel, WM_MOUSEMOVE, 0, lp);
                            SendMessageW(panel, WM_LBUTTONDOWN, 1, lp);
                            SendMessageW(panel, WM_LBUTTONUP, 0, lp);
                            pressed = true;
                        }
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(15));
        };
        drop(peer);
        TARGET.set(None);
        drop(win);
        CoUninitialize();
        SetThreadDesktop(old);
        CloseDesktop(desk);
        let selected = dir.join("receipt").is_file();
        assert_eq!(std::fs::read(folder.join("保留.txt")).unwrap(), b"original");
        println!("simulated Explorer press and pin={dropped}, original retained");
        println!("private dialog={seen}, panel visible={placed}, panel click={pressed}, exact file={selected}, dialog exited={done}");
        if dir.parent() == Some(std::env::temp_dir().as_path())
            && dir.file_name() == Some(std::ffi::OsStr::new(&name))
        {
            std::fs::remove_dir_all(&dir).unwrap();
        }
        assert!(done && selected && pressed);
    }
}

#[test]
#[ignore = "isolated common Save dialog, only answers the fixture's own prompt"]
fn common_save_prompt_authorizes_only_the_selected_temporary_copy() {
    let name = format!("Mori-Dialog-copy-{}", draft::id().unwrap());
    let dir = std::env::temp_dir().join(&name);
    std::fs::create_dir(&dir).unwrap();
    let target = dir.join(DRAFT_NAME);
    std::fs::write(&target, b"before").unwrap();
    unsafe {
        let old = GetThreadDesktop(windows_sys::Win32::System::Threading::GetCurrentThreadId());
        let desk = CreateDesktopW(wide(&name).as_ptr(), null(), null(), 0, GENERIC_ALL, null());
        assert!(!desk.is_null() && SetThreadDesktop(desk) != 0);
        assert!(FindWindowW(windows_sys::core::w!("Shell_TrayWnd"), null()).is_null());
        let peer = ShellPeer::start(&dir, &name);
        let belongs = |w: HWND| {
            let mut pid = 0;
            !w.is_null() && GetWindowThreadProcessId(w, &mut pid) != 0 && pid == peer.id
        };
        let mut save: HWND = null_mut();
        let mut answered = false;
        let mut stage = 0;
        let until = Instant::now() + Duration::from_secs(12);
        let done = loop {
            let mut msg: MSG = zeroed();
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if let Some(result) = peer.status() {
                break result;
            }
            if Instant::now() >= until {
                break false;
            }
            if save.is_null() {
                let w = FindWindowW(windows_sys::core::w!("#32770"), wide(TITLE).as_ptr());
                if belongs(w) {
                    stage = 1;
                    TARGET.set(Some(w));
                    if let Some(d) = Dialog::detect(w)
                        .filter(|d| d.mode == "save" && read(d.edit).as_deref() == Some(DRAFT_NAME))
                    {
                        stage = 2;
                        // The dialog belongs to the fixture and its only destination
                        // is the just-created temporary file in this test directory.
                        if d.folder_hint().as_deref() == Some(dir.as_path()) {
                            save = w;
                            stage = 3;
                            PostMessageW(w, WM_COMMAND, IDOK as usize, d.button as isize);
                        }
                    }
                }
            } else if !answered {
                let mut prompt = GetLastActivePopup(save);
                if prompt.is_null() || prompt == save {
                    prompt = GetWindow(save, GW_ENABLEDPOPUP)
                }
                if prompt != save
                    && belongs(prompt)
                    && GetWindow(prompt, GW_OWNER) == save
                    && class(prompt, "#32770")
                    && IsWindowVisible(prompt) != 0
                    && IsWindowEnabled(save) == 0
                {
                    stage = 4;
                    let mut yes: HWND = null_mut();
                    unsafe extern "system" fn find_yes(w: HWND, p: isize) -> i32 {
                        if GetDlgCtrlID(w) == IDYES && class(w, "Button") && IsWindowVisible(w) != 0
                        {
                            *(p as *mut HWND) = w;
                            return 0;
                        }
                        1
                    }
                    EnumChildWindows(prompt, Some(find_yes), (&mut yes as *mut HWND) as isize);
                    if belongs(yes) && IsWindowVisible(yes) != 0 && IsWindowEnabled(yes) != 0 {
                        answered = PostMessageW(yes, BM_CLICK, 0, 0) != 0;
                    } else if !child(prompt, "DirectUIHWND").is_null() {
                        // The common-controls task dialog can use windowless buttons.
                        stage = 5;
                        answered = PostMessageW(
                            prompt,
                            windows_sys::Win32::UI::Controls::TDM_CLICK_BUTTON as u32,
                            IDYES as usize,
                            0,
                        ) != 0;
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(25));
        };
        drop(peer);
        TARGET.set(None);
        SetThreadDesktop(old);
        CloseDesktop(desk);
        let content = std::fs::read(&target).unwrap();
        std::fs::remove_file(target).unwrap();
        std::fs::remove_dir(dir).unwrap();
        println!(
            "save stage={stage}, fixture selected={}, native prompt answered={answered}, child exited={done}",
            !save.is_null()
        );
        assert!(answered && done);
        assert_eq!(content, b"new copy");
    }
}
fn exercise_dialog(mode: &str) {
    let save = mode == "save";
    let folder = mode == "folder";
    let name = format!("Mori-Dialog-{mode}-{}", draft::id().unwrap());
    let dir = std::env::temp_dir().join(&name);
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join(if save || folder { DEST } else { "材料 1.txt" });
    if save || folder {
        std::fs::create_dir(&path).unwrap()
    } else {
        std::fs::write(&path, b"test").unwrap()
    }
    unsafe {
        let previous =
            GetThreadDesktop(windows_sys::Win32::System::Threading::GetCurrentThreadId());
        let desktop = CreateDesktopW(wide(&name).as_ptr(), null(), null(), 0, GENERIC_ALL, null());
        assert!(!desktop.is_null() && SetThreadDesktop(desktop) != 0);
        assert!(FindWindowW(windows_sys::core::w!("Shell_TrayWnd"), null()).is_null());
        let child = ShellPeer::start(&dir, &name);
        let mut attempted = false;
        let mut preserved = !save;
        let mut changed_at = None;
        let mut checked = false;
        let mut navigation: Option<(Dialog, Pending)> = None;
        let mut probe = Probe::default();
        let start = Instant::now();
        let until = start + Duration::from_secs(12);
        let (mut appeared, mut detected, mut applied) = (false, false, false);
        let ok = loop {
            // The native host runs a message loop. Service synchronous
            // desktop messages here as well, including during dialog teardown.
            let mut msg: MSG = zeroed();
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if let Some(ok) = child.status() {
                break ok;
            }
            if Instant::now() >= until {
                break false;
            }
            let w = FindWindowW(windows_sys::core::w!("#32770"), wide(TITLE).as_ptr());
            let mut pid = 0;
            if !w.is_null() && GetWindowThreadProcessId(w, &mut pid) != 0 && pid == child.id {
                appeared = true;
                TARGET.set(Some(w));
                if !attempted {
                    if let Some(d) = probe.scan(false) {
                        detected = d.area().is_some() && d.mode == mode;
                        if detected && (!save || read(d.edit).as_deref() == Some(DRAFT_NAME)) {
                            attempted = true;
                            println!("accepted {mode} dialog after {:?}", start.elapsed());
                            if save {
                                // Explorer can show Open on the same Save button while a directory
                                // is highlighted. This private dialog must remain destination-only.
                                let caption = read(d.button).unwrap();
                                let set_caption = |v: &str| {
                                    send(d.button, WM_SETTEXT, 0, wide(v).as_ptr() as isize, 80)
                                };
                                assert_eq!(set_caption("打开(&O)"), Some(1));
                                let switched = Dialog::detect(w).unwrap();
                                assert_eq!(probe.remember_intent(switched).mode, "save");
                                assert!(d.current() && d.capture(6, false).is_none());
                                assert_eq!(set_caption(&caption), Some(1));
                                // The explicit Add button starts at this location without reading the draft name.
                                assert_eq!(d.folder_hint().as_deref(), path.parent());
                                // A user can type while the folder request is on the worker.
                                // An old choice must not overwrite or confirm the new text.
                                let stale = d.capture(7, true).unwrap();
                                let edit = "刚改过的文件名.txt";
                                assert_eq!(
                                    send(d.edit, WM_SETTEXT, 0, wide(edit).as_ptr() as isize, 80),
                                    Some(1)
                                );
                                assert!(d.apply(&path, stale).is_err());
                                assert_eq!(read(d.edit).as_deref(), Some(edit));
                                assert_eq!(
                                    send(
                                        d.edit,
                                        WM_SETTEXT,
                                        0,
                                        wide(DRAFT_NAME).as_ptr() as isize,
                                        80
                                    ),
                                    Some(1)
                                );
                            } else if !folder {
                                assert!(d.apply(&path, d.capture(4, true).unwrap()).is_err());
                            }
                            match d.apply(&path, d.capture(1, save || folder).unwrap()) {
                                Ok(pending) => {
                                    applied = true;
                                    navigation = pending.map(|p| (d, p));
                                }
                                Err(problem) => println!("dialog error {problem}"),
                            }
                        }
                    }
                } else if save && !checked && dir.join("receipt").is_file() {
                    let start = changed_at.get_or_insert_with(Instant::now);
                    if start.elapsed() >= Duration::from_millis(240) {
                        // A dialog can still have an HWND while it is closing.
                        // Observe it only once, then let the child finish before asserting.
                        checked = true;
                        if let Some((d, p)) = navigation.take() {
                            let field = || read(d.edit);
                            let set = |v: &str| {
                                send(d.edit, WM_SETTEXT, 0, wide(v).as_ptr() as isize, 80)
                                    == Some(1)
                            };
                            let original = d.settle(&p).is_ok()
                                && d.current()
                                && field().as_deref() == Some(DRAFT_NAME);
                            let rolled_back =
                                set("") && d.restore(&p) && field().as_deref() == Some(DRAFT_NAME);
                            let newer = "用户后来输入的名称.txt";
                            let typed =
                                set(newer) && d.restore(&p) && field().as_deref() == Some(newer);
                            let empty = set("");
                            send(
                                d.edit,
                                windows_sys::Win32::UI::Controls::EM_SETMODIFY,
                                1,
                                0,
                                60,
                            );
                            let removed = empty && d.restore(&p) && field().as_deref() == Some("");
                            println!("save name={original}, shell clear={rolled_back}, user rename={typed}, user clear={removed}");
                            preserved = original && rolled_back && typed && removed;
                        }
                        PostMessageW(w, WM_CLOSE, 0, 0);
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(25));
        };
        drop(child);
        TARGET.set(None);
        SetThreadDesktop(previous);
        CloseDesktop(desktop);
        let selected = dir.join("receipt").is_file();
        if selected {
            std::fs::remove_file(dir.join("receipt")).unwrap();
        }
        if save || folder {
            std::fs::remove_dir(path).unwrap()
        } else {
            std::fs::remove_file(path).unwrap()
        }
        std::fs::remove_dir(dir).unwrap();
        println!("file picker appeared={appeared}, detected={detected}, applied={applied}, receipt={selected}, returned={ok}");
        assert!(
            ok && detected && applied && selected && preserved,
            "name preserved={preserved}"
        );
    }
}
