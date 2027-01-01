//! Offer one PNG as an OLE virtual file. The shell owns the media after
//! SetData; nothing is placed on the clipboard or written to disk.
use super::*;
use windows::{
    core::Interface,
    Win32::System::Com::{
        IDataObject, DVASPECT_CONTENT, FORMATETC, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
    },
};
use windows_sys::Win32::{
    System::{
        DataExchange::RegisterClipboardFormatW,
        Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE},
        Ole::DROPEFFECT_COPY,
    },
    UI::Shell::{
        SHCreateDataObject, SHDoDragDrop, CFSTR_FILECONTENTS, CFSTR_FILEDESCRIPTORW, FD_ATTRIBUTES,
        FD_FILESIZE, FILEGROUPDESCRIPTORW,
    },
};
unsafe fn format(name: *const u16, index: i32) -> FORMATETC {
    FORMATETC {
        cfFormat: RegisterClipboardFormatW(name) as u16,
        ptd: null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: index,
        tymed: TYMED_HGLOBAL.0 as u32,
    }
}
unsafe fn set(data: &IDataObject, format: FORMATETC, bytes: &[u8]) -> Option<()> {
    if format.cfFormat == 0 || bytes.is_empty() {
        return None;
    }
    let mem = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
    if mem.is_null() {
        return None;
    }
    let ptr = GlobalLock(mem);
    if ptr.is_null() {
        GlobalFree(mem);
        return None;
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.cast(), bytes.len());
    GlobalUnlock(mem);
    let medium = STGMEDIUM {
        tymed: format.tymed,
        u: STGMEDIUM_0 {
            hGlobal: windows::Win32::Foundation::HGLOBAL(mem),
        },
        pUnkForRelease: Default::default(),
    };
    if data.SetData(&format, &medium, true).is_err() {
        GlobalFree(mem);
        return None;
    }
    Some(())
}
#[cfg(test)]
pub(in super::super) unsafe fn test_text(value: &str, private: bool) -> IDataObject {
    let obj = object("测试.png", b"test").unwrap();
    let mut text = format(CFSTR_FILEDESCRIPTORW, -1);
    text.cfFormat = 13;
    let bytes = wide(value)
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>();
    set(&obj, text, &bytes).unwrap();
    if private {
        set(
            &obj,
            format(wide("Mori.PrivateClipboard").as_ptr(), -1),
            &[1],
        )
        .unwrap();
    }
    obj
}
unsafe fn object(name: &str, png: &[u8]) -> Option<IDataObject> {
    if !documents::leaf(name) || !name.ends_with(".png") || png.len() > u32::MAX as usize {
        return None;
    }
    let mut raw = null_mut();
    if SHCreateDataObject(
        null(),
        0,
        null(),
        null_mut(),
        (&IDataObject::IID as *const windows::core::GUID).cast(),
        &mut raw,
    ) < 0
        || raw.is_null()
    {
        return None;
    }
    let data = IDataObject::from_raw(raw);
    let mut group: FILEGROUPDESCRIPTORW = zeroed();
    group.cItems = 1;
    group.fgd[0].dwFlags = (FD_FILESIZE | FD_ATTRIBUTES) as u32;
    group.fgd[0].dwFileAttributes = 0x80;
    group.fgd[0].nFileSizeLow = png.len() as u32;
    let mut file = [0; 260];
    for (dst, src) in file.iter_mut().zip(name.encode_utf16()) {
        *dst = src
    }
    group.fgd[0].cFileName = file;
    let header = std::slice::from_raw_parts(
        (&group as *const FILEGROUPDESCRIPTORW).cast(),
        size_of::<FILEGROUPDESCRIPTORW>(),
    );
    set(&data, format(CFSTR_FILEDESCRIPTORW, -1), header)?;
    set(&data, format(CFSTR_FILECONTENTS, 0), png)?;
    set(&data, format(wide("Mori.Shelf.PngDrag").as_ptr(), -1), &[1])?;
    Some(data)
}
pub(in super::super::super) unsafe fn drag(owner: HWND, name: &str, mut bytes: Vec<u8>) -> bool {
    let data = object(name, &bytes);
    bytes.fill(0);
    let Some(data) = data else { return false };
    let mut effect = 0;
    SHDoDragDrop(
        owner,
        data.as_raw(),
        null_mut(),
        DROPEFFECT_COPY,
        &mut effect,
    ) >= 0
        && effect & DROPEFFECT_COPY != 0
}
#[test]
fn virtual_screenshot_uses_only_ole_memory() {
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        let input = b"synthetic bytes";
        let obj = object("截图-100.png", input).unwrap();
        assert!(object("..\\private.png", input).is_none());
        for (name, n) in [(CFSTR_FILEDESCRIPTORW, -1), (CFSTR_FILECONTENTS, 0)] {
            let mut medium = obj.GetData(&format(name, n)).unwrap();
            let h = medium.u.hGlobal.0;
            let data = GlobalLock(h);
            assert!(!data.is_null());
            if n == 0 {
                assert_eq!(
                    std::slice::from_raw_parts(data.cast::<u8>(), input.len()),
                    input
                )
            } else {
                let group = std::ptr::read_unaligned(data.cast::<FILEGROUPDESCRIPTORW>());
                let count = group.cItems;
                let bytes = group.fgd[0].nFileSizeLow;
                assert_eq!((count, bytes), (1, input.len() as u32))
            }
            GlobalUnlock(h);
            windows_sys::Win32::System::Ole::ReleaseStgMedium(
                (&mut medium as *mut STGMEDIUM).cast(),
            );
        }
        drop(obj);
        CoUninitialize();
    }
}
