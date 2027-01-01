//! A drop target lives exactly as long as its taskbar or shelf HWND.
//! OLE stages the payload in this process. No message accepts a raw data
//! pointer or a file path; the UI revalidates the destination after GetData.
use super::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
pub(super) use store::island::DropData;
use windows::{
    core::implement,
    Win32::{
        Foundation::{HWND as Window, POINTL},
        System::{
            Com::{IDataObject, DVASPECT_CONTENT, FORMATETC, STGMEDIUM, TYMED_GDI, TYMED_HGLOBAL},
            Ole::{
                IDropTarget, IDropTarget_Impl, RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop,
                DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_MOVE, DROPEFFECT_NONE,
            },
            SystemServices::MODIFIERKEYS_FLAGS,
        },
    },
};
use windows_sys::Win32::System::{
    DataExchange::RegisterClipboardFormatW,
    Memory::{GlobalLock, GlobalSize, GlobalUnlock},
};
const FILES: u16 = 15;
const TEXT: u16 = 13;
const DIB: u16 = 8;
const DIB5: u16 = 17;
const BITMAP: u16 = 2;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Files,
    Text,
    Image,
    Shot,
}
#[derive(Clone, Copy)]
struct Offer {
    kind: Kind,
    format: u16,
    index: i32,
}
fn format(id: u16, index: i32) -> FORMATETC {
    FORMATETC {
        cfFormat: id,
        ptd: null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: index,
        tymed: if id == BITMAP {
            TYMED_GDI.0 as u32
        } else {
            TYMED_HGLOBAL.0 as u32
        },
    }
}
fn registered(name: &str) -> u16 {
    unsafe { RegisterClipboardFormatW(wide(name).as_ptr()) as u16 }
}
fn inspect(obj: &IDataObject) -> Option<Offer> {
    let offers = |fmt: u16, n| fmt != 0 && unsafe { obj.QueryGetData(&format(fmt, n)) }.0 == 0;
    for private in [
        "ExcludeClipboardContentFromMonitorProcessing",
        "Mori.PrivateClipboard",
        "Mori.TransientVerificationCode",
    ] {
        let f = registered(private);
        if f == 0 || offers(f, -1) {
            return None;
        }
    }
    if offers(FILES, -1) {
        return Some(Offer {
            kind: Kind::Files,
            format: FILES,
            index: -1,
        });
    }
    if offers(TEXT, -1) {
        return Some(Offer {
            kind: Kind::Text,
            format: TEXT,
            index: -1,
        });
    }
    let virtual_file = registered("FileContents");
    if offers(registered("Mori.Shelf.PngDrag"), -1) && offers(virtual_file, 0) {
        return Some(Offer {
            kind: Kind::Shot,
            format: virtual_file,
            index: 0,
        });
    }
    for fmt in [registered("PNG"), DIB5, DIB, BITMAP] {
        if offers(fmt, -1) {
            return Some(Offer {
                kind: Kind::Image,
                format: fmt,
                index: -1,
            });
        }
    }
    let url = registered("UniformResourceLocatorW");
    offers(url, -1).then_some(Offer {
        kind: Kind::Text,
        format: url,
        index: -1,
    })
}
struct Medium(STGMEDIUM);
impl Drop for Medium {
    fn drop(&mut self) {
        unsafe { ReleaseStgMedium(&mut self.0) }
    }
}
fn bitmap(handle: HBITMAP) -> Option<Vec<u8>> {
    unsafe {
        let mut b: BITMAP = zeroed();
        if handle.is_null()
            || GetObjectW(
                handle,
                size_of::<BITMAP>() as _,
                (&mut b as *mut BITMAP).cast(),
            ) == 0
        {
            return None;
        }
        let (w, h) = (b.bmWidth, b.bmHeight);
        if !(1..=8192).contains(&w) || !(1..=8192).contains(&h) || w * h > 12_000_000 {
            return None;
        }
        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader.biSize = 40;
        info.bmiHeader.biWidth = w;
        info.bmiHeader.biHeight = -h;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut bytes = vec![0; 40 + (w * h * 4) as usize];
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return None;
        }
        let read = GetDIBits(
            dc,
            handle,
            0,
            h as _,
            bytes[40..].as_mut_ptr().cast(),
            &mut info,
            DIB_RGB_COLORS,
        );
        DeleteDC(dc);
        if read != h {
            return None;
        }
        std::ptr::copy_nonoverlapping(
            (&info.bmiHeader as *const BITMAPINFOHEADER).cast::<u8>(),
            bytes.as_mut_ptr(),
            40,
        );
        Some(bytes)
    }
}
impl Offer {
    fn read(self, obj: &IDataObject, copy: bool) -> Option<DropData> {
        let fmt = format(self.format, self.index);
        let medium = Medium(unsafe { obj.GetData(&fmt) }.ok()?);
        if medium.0.tymed != fmt.tymed {
            return None;
        }
        if self.format == BITMAP {
            return bitmap(unsafe { medium.0.u.hBitmap.0 }).map(DropData::Dib);
        }
        let h = unsafe { medium.0.u.hGlobal.0 };
        if h.is_null() {
            return None;
        }
        if self.kind == Kind::Files {
            let count = unsafe {
                windows_sys::Win32::UI::Shell::DragQueryFileW(h, u32::MAX, null_mut(), 0)
            };
            if !(1..=128).contains(&count) {
                return None;
            }
            let paths = unsafe { paths_from_drop_limit(h, 128) };
            if paths.len() != count as usize || paths.iter().any(|p| !p.is_absolute()) {
                return None;
            }
            return Some(DropData::Files(paths, copy));
        }
        let n = unsafe { GlobalSize(h) };
        if n == 0
            || n > if self.kind == Kind::Text {
                2 * 1024 * 1024
            } else {
                48 * 1024 * 1024 + 128
            }
        {
            return None;
        }
        let bytes = unsafe {
            let p = GlobalLock(h);
            if p.is_null() {
                return None;
            }
            let v = std::slice::from_raw_parts(p.cast::<u8>(), n).to_vec();
            GlobalUnlock(h);
            v
        };
        if self.kind == Kind::Text {
            let mut units = Vec::with_capacity(n / 2);
            for pair in bytes.chunks_exact(2) {
                let ch = u16::from_le_bytes([pair[0], pair[1]]);
                if ch == 0 {
                    let value = String::from_utf16(&units).ok()?;
                    return (!value.trim().is_empty() && value.len() <= 1 << 20)
                        .then_some(DropData::Text(value));
                }
                units.push(ch);
            }
            None
        } else if matches!(self.format, DIB | DIB5) {
            Some(DropData::Dib(bytes))
        } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") && bytes.len() <= photos::MAX {
            Some(DropData::Png(std::sync::Arc::new(bytes)))
        } else {
            None
        }
    }
}
#[derive(Clone, PartialEq, Eq, Default)]
pub(super) enum Zone {
    #[default]
    Blocked,
    Column(String, String, bool),
    Shortcut(u64),
    Phone(String, u64),
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Intent {
    pub kind: Kind,
    pub copy: bool,
    pub can_copy: bool,
    pub x: i32,
    pub y: i32,
}
impl Intent {
    pub fn hint(self) -> u32 {
        match self.kind {
            Kind::Text => 1,
            Kind::Shot | Kind::Image => 2,
            Kind::Files if self.copy => 3,
            _ => 4,
        }
    }
}
pub(super) enum Event {
    Leave,
    Over(Intent),
    Commit(Intent, Zone, DropData),
}
struct Channel {
    owner: HWND,
    window: HWND,
    enabled: Cell<bool>,
    request: RefCell<Option<Event>>,
    response: RefCell<Zone>,
}
impl Channel {
    fn ask(&self, event: Event) -> Zone {
        if !self.enabled.get() || self.request.borrow().is_some() {
            return Zone::Blocked;
        }
        self.response.take();
        self.request.replace(Some(event));
        unsafe {
            SendMessageW(self.owner, DRAG, self.window as usize, 0);
        }
        self.request.take();
        self.response.take()
    }
}
#[implement(IDropTarget)]
struct Target {
    channel: Rc<Channel>,
    current: Cell<Option<(Offer, u32)>>,
    approved: RefCell<Zone>,
    nonce: Cell<u64>,
}
impl Target {
    fn intent(&self, keys: MODIFIERKEYS_FLAGS, p: &POINTL) -> Option<(Intent, Offer)> {
        let (offer, allowed) = self.current.get()?;
        let can_copy = allowed & DROPEFFECT_COPY.0 != 0;
        let copy = offer.kind != Kind::Files || keys.0 & 8 != 0 || allowed & DROPEFFECT_MOVE.0 == 0;
        if copy && !can_copy {
            return None;
        }
        Some((
            Intent {
                kind: offer.kind,
                copy,
                can_copy,
                x: p.x,
                y: p.y,
            },
            offer,
        ))
    }
}
impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        obj: Option<&IDataObject>,
        k: MODIFIERKEYS_FLAGS,
        p: &POINTL,
        e: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        self.DragLeave()?;
        if e.is_null() {
            return Ok(());
        }
        let allowed = unsafe { (*e).0 };
        let generation = self.nonce.get();
        let incoming = obj.and_then(inspect);
        if self.nonce.get() == generation {
            self.current.set(incoming.map(|offer| (offer, allowed)));
        }
        self.DragOver(k, p, e)
    }
    fn DragOver(
        &self,
        k: MODIFIERKEYS_FLAGS,
        p: &POINTL,
        e: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        if e.is_null() {
            return Ok(());
        }
        let (zone, mode) = if let Some((intent, _)) = self.intent(k, p) {
            let zone = self.channel.ask(Event::Over(intent));
            let mode = match zone {
                Zone::Blocked => DROPEFFECT_NONE,
                Zone::Phone(..) | Zone::Shortcut(_) => DROPEFFECT_COPY,
                Zone::Column(..) if intent.copy => DROPEFFECT_COPY,
                _ => DROPEFFECT_MOVE,
            };
            (zone, mode)
        } else {
            self.channel.ask(Event::Leave);
            (Zone::Blocked, DROPEFFECT_NONE)
        };
        self.approved.replace(zone);
        unsafe { *e = mode }
        Ok(())
    }
    fn DragLeave(&self) -> windows::core::Result<()> {
        self.nonce.set(self.nonce.get().wrapping_add(1));
        self.approved.take();
        if self.current.take().is_some() {
            self.channel.ask(Event::Leave);
        }
        Ok(())
    }
    fn Drop(
        &self,
        obj: Option<&IDataObject>,
        k: MODIFIERKEYS_FLAGS,
        p: &POINTL,
        e: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        if e.is_null() {
            return self.DragLeave();
        }
        unsafe { *e = DROPEFFECT_NONE }
        let mark = self.nonce.get();
        let zone = self.approved.take();
        if zone != Zone::Blocked {
            if let (Some(data), Some((intent, offer))) = (obj, self.intent(k, p)) {
                if let Some(content) = offer.read(
                    data,
                    intent.copy || matches!(zone, Zone::Phone(..) | Zone::Shortcut(_)),
                ) {
                    // A COM producer can pump messages inside GetData.
                    if self.nonce.get() == mark
                        && self.channel.ask(Event::Commit(intent, zone, content)) != Zone::Blocked
                    {
                        // The shelf owns a negotiated move. Explorer or an
                        // editor must never perform a second source deletion.
                        unsafe { *e = DROPEFFECT_COPY }
                    }
                }
            }
        }
        if self.nonce.get() == mark {
            self.DragLeave()?;
        }
        Ok(())
    }
}
pub(super) struct Registration(Rc<Channel>);
impl Registration {
    pub(super) fn new(window: HWND, owner: HWND) -> Option<Self> {
        let channel = Rc::new(Channel {
            owner,
            window,
            enabled: Cell::new(true),
            request: Default::default(),
            response: Default::default(),
        });
        let target: IDropTarget = Target {
            channel: channel.clone(),
            current: Cell::new(None),
            approved: Default::default(),
            nonce: Cell::new(0),
        }
        .into();
        unsafe { RegisterDragDrop(Window(window), &target) }.ok()?;
        Some(Self(channel))
    }
    pub(super) fn matches(&self, w: HWND) -> bool {
        self.0.window == w && self.0.enabled.get()
    }
    pub(super) fn receive(&self) -> Option<Event> {
        self.0.request.take()
    }
    pub(super) fn accept(&self, zone: Zone) {
        self.0.response.replace(zone);
    }
}
impl Drop for Registration {
    fn drop(&mut self) {
        self.0.enabled.set(false);
        unsafe {
            let _ = RevokeDragDrop(Window(self.0.window));
        }
    }
}

#[test]
fn shell_text_enters_the_collapsed_shelf_without_using_the_clipboard() {
    use windows_sys::Win32::System::Ole::{OleInitialize, OleUninitialize};
    let root = std::env::temp_dir().join(format!("mori-ole-{}", draft::id().unwrap()));
    unsafe {
        assert!(OleInitialize(null()) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            super::super::tests::receipt(host);
            let protected = cards::virtual_file::test_text("私密内容", true);
            assert!(inspect(&protected).is_none());
            let data = cards::virtual_file::test_text("整理会议记录", false);
            let mut face = Surface::create(host.hwnd, null_mut()).unwrap();
            face.drops = Registration::new(face.w, host.hwnd);
            let port = face.drops.as_ref().unwrap().0.clone();
            {
                let mut state = host.island.borrow_mut();
                state.face = Some(face);
                state.anchor = [0, 0, 220, 36];
            }
            let drop: IDropTarget = Target {
                channel: port,
                current: Default::default(),
                approved: Default::default(),
                nonce: Default::default(),
            }
            .into();
            let mut effect = DROPEFFECT(DROPEFFECT_MOVE.0 | DROPEFFECT_COPY.0);
            let at = POINTL { x: 21, y: 18 };
            drop.DragEnter(&data, MODIFIERKEYS_FLAGS(0), at, &mut effect)
                .unwrap();
            assert_eq!(effect, DROPEFFECT_COPY);
            assert_eq!(host.island.borrow().dragging.hint(), 1);
            assert_eq!(host.island.borrow().animation.target, Panel::Shelf);
            drop.DragLeave().unwrap();
            assert_eq!(host.island.borrow().dragging.hint(), 0);
            drop.DragEnter(&data, MODIFIERKEYS_FLAGS(0), at, &mut effect)
                .unwrap();
            drop.Drop(&data, MODIFIERKEYS_FLAGS(0), at, &mut effect)
                .unwrap();
            assert_eq!(effect, DROPEFFECT_COPY);
            assert!(host.island.borrow().dragging.holds(millis()));
        }
        OleUninitialize();
    }
    std::fs::remove_dir_all(root).unwrap();
}
