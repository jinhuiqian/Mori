//! The common dialog owns confirmation and extension handling. Retain
//! only the identity presented at its overwrite prompt, never a raw approval bit.
use super::super::{disk::scan::FileRef, documents, store};
use std::{
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use windows::{
    core::{implement, Result as ComResult, HSTRING},
    Win32::{System::Com::*, UI::Shell::*},
};
use windows_sys::Win32::Foundation::HWND;

unsafe fn path(item: &IShellItem) -> Option<PathBuf> {
    let value = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
    let dest = PathBuf::from(std::ffi::OsString::from_wide(value.as_wide()));
    CoTaskMemFree(Some(value.0.cast()));
    Some(dest)
}

#[implement(IFileDialogEvents)]
struct Monitor {
    overwrite: Arc<Mutex<Option<FileRef>>>,
}
#[allow(non_snake_case)]
impl IFileDialogEvents_Impl for Monitor_Impl {
    fn OnFileOk(&self, _: Option<&IFileDialog>) -> ComResult<()> {
        Ok(())
    }
    fn OnFolderChange(&self, _: Option<&IFileDialog>) -> ComResult<()> {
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
    fn OnShareViolation(
        &self,
        _: Option<&IFileDialog>,
        _: Option<&IShellItem>,
    ) -> ComResult<FDE_SHAREVIOLATION_RESPONSE> {
        Ok(FDESVR_DEFAULT)
    }
    fn OnOverwrite(
        &self,
        _: Option<&IFileDialog>,
        item: Option<&IShellItem>,
    ) -> ComResult<FDE_OVERWRITE_RESPONSE> {
        let current = item
            .and_then(|i| unsafe { path(i) })
            .and_then(|p| FileRef::from_path(p, false));
        if let Ok(mut slot) = self.overwrite.lock() {
            *slot = current
        }
        Ok(FDEOR_DEFAULT)
    }
}

unsafe fn add_places(dialog: &IFileDialog, places: Vec<PathBuf>) {
    for p in places.into_iter().rev() {
        if let Ok(item) =
            SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(p.as_os_str()), None)
        {
            let _ = dialog.AddPlace(&item, FDAP_TOP);
        }
    }
}
unsafe fn filter(
    dialog: &IFileDialog,
    name: windows::core::PCWSTR,
    pattern: windows::core::PCWSTR,
) -> ComResult<()> {
    dialog.SetFileTypes(&[Common::COMDLG_FILTERSPEC {
        pszName: name,
        pszSpec: pattern,
    }])
}

const CANCELLED: windows::core::HRESULT = windows::core::HRESULT::from_win32(1223);
pub(super) unsafe fn open(
    owner: HWND,
    base: &Path,
    multi: bool,
    wallpaper: bool,
) -> Result<Vec<PathBuf>, &'static str> {
    open_named(owner, base, multi, wallpaper, None)
}
pub(super) unsafe fn open_named(
    owner: HWND,
    base: &Path,
    multi: bool,
    wallpaper: bool,
    title: Option<&str>,
) -> Result<Vec<PathBuf>, &'static str> {
    const FAILED: &str = "未能打开文件选择窗口。";
    let places = store::island::recent::save_places(base);
    let picker: IFileOpenDialog =
        CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).map_err(|_| FAILED)?;
    let mut options = FOS_FORCEFILESYSTEM
        | FOS_PATHMUSTEXIST
        | FOS_FILEMUSTEXIST
        | FOS_NOCHANGEDIR
        | FOS_DONTADDTORECENT;
    if multi {
        options |= FOS_ALLOWMULTISELECT;
    }
    picker.SetOptions(options).map_err(|_| FAILED)?;
    if let Some(caption) = title {
        picker
            .SetTitle(&HSTRING::from(caption))
            .map_err(|_| FAILED)?;
        picker
            .SetOkButtonLabel(windows::core::w!("重新定位"))
            .map_err(|_| FAILED)?;
    }
    if wallpaper {
        filter(
            &picker,
            windows::core::w!("图片和动画"),
            windows::core::w!("*.png;*.jpg;*.jpeg;*.gif"),
        )
        .map_err(|_| FAILED)?;
    } else {
        filter(
            &picker,
            windows::core::w!("所有文件"),
            windows::core::w!("*.*"),
        )
        .map_err(|_| FAILED)?;
    }
    add_places(&picker, places());
    if let Err(error) = picker.Show(windows::Win32::Foundation::HWND(owner)) {
        return if error.code() == CANCELLED {
            Ok(vec![])
        } else {
            Err(FAILED)
        };
    }
    const CHANGED: &str = "文件已变化，请重新选择。";
    let items = picker.GetResults().map_err(|_| CHANGED)?;
    let count = items.GetCount().map_err(|_| CHANGED)?;
    if !multi && count != 1 {
        return Err(CHANGED);
    }
    (0..count)
        .map(|i| path(&items.GetItemAt(i).map_err(|_| CHANGED)?).ok_or(CHANGED))
        .collect()
}
pub(super) unsafe fn choose(
    owner: HWND,
    base: &Path,
    name: &str,
) -> Result<Option<documents::SaveTarget>, &'static str> {
    const FAILED: &str = "无法打开另存窗口，请重试。";
    let dialog: IFileDialog =
        CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).map_err(|_| FAILED)?;
    run(owner, base, name, &dialog)
}

pub(super) unsafe fn run(
    owner: HWND,
    base: &Path,
    name: &str,
    dialog: &IFileDialog,
) -> Result<Option<documents::SaveTarget>, &'static str> {
    const FAILED: &str = "无法打开另存窗口，请重试。";
    let places = store::island::recent::save_places(base);
    dialog
        .SetOptions(
            FOS_FORCEFILESYSTEM
                | FOS_PATHMUSTEXIST
                | FOS_NOCHANGEDIR
                | FOS_OVERWRITEPROMPT
                | FOS_DONTADDTORECENT,
        )
        .map_err(|_| FAILED)?;
    if documents::leaf(name) && !documents::reserved(name) {
        let _ = dialog.SetFileName(&HSTRING::from(name));
        // Renaming a report to a bare name keeps its ordinary document
        // extension. Never infer an executable suffix from a received file.
        if let Some((_, ext)) = name.rsplit_once('.') {
            if documents::previewable(name)
                || documents::viewable(name)
                || matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "zip" | "7z" | "rar" | "odt" | "ods"
                )
            {
                let _ = dialog.SetDefaultExtension(&HSTRING::from(ext));
            }
        }
    }
    if name.to_ascii_lowercase().ends_with(".png") {
        filter(
            dialog,
            windows::core::w!("PNG 图片"),
            windows::core::w!("*.png"),
        )
        .map_err(|_| FAILED)?;
    } else {
        filter(
            dialog,
            windows::core::w!("所有文件"),
            windows::core::w!("*.*"),
        )
        .map_err(|_| FAILED)?;
    }
    add_places(dialog, places());
    let overwrite = Arc::new(Mutex::new(None));
    let monitor: IFileDialogEvents = Monitor {
        overwrite: overwrite.clone(),
    }
    .into();
    let cookie = dialog.Advise(&monitor).map_err(|_| FAILED)?;
    let answer = dialog.Show(windows::Win32::Foundation::HWND(owner));
    let _ = dialog.Unadvise(cookie);
    if let Err(error) = answer {
        return if error.code() == CANCELLED {
            Ok(None)
        } else {
            Err(FAILED)
        };
    }
    let selected =
        path(&dialog.GetResult().map_err(|_| FAILED)?).ok_or("请选择文件系统中的位置。")?;
    let prior = overwrite.lock().ok().and_then(|mut slot| slot.take());
    Ok(Some(documents::SaveTarget::from_dialog(selected, prior)))
}
