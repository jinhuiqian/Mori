//! The test process uses real HGLOBAL allocations and a thread-local format
//! table. No unit test may open or modify the user's Windows clipboard.
#![allow(non_snake_case)]
use std::{
    cell::RefCell,
    collections::BTreeMap,
    ptr::{null, null_mut},
    sync::atomic::{AtomicU32, Ordering},
};
pub(super) use windows_sys::Win32::System::DataExchange::{
    GetClipboardFormatNameW, RegisterClipboardFormatW,
};
use windows_sys::Win32::{Foundation::*, UI::WindowsAndMessaging::*};

#[derive(Default)]
struct Board {
    sequence: u32,
    open: Option<HWND>,
    owner: HWND,
    data: BTreeMap<u32, HANDLE>,
}
impl Drop for Board {
    fn drop(&mut self) {
        for h in self.data.values() {
            unsafe {
                GlobalFree(*h);
            }
        }
    }
}
thread_local! {static BOARD:RefCell<Board>=RefCell::default();}
// Windows numbers writes across the whole session. Keep each test's payload
// isolated, but never reuse a number marked as restored by an earlier test.
static NEXT_SEQUENCE: AtomicU32 = AtomicU32::new(1);
pub(super) unsafe fn OpenClipboard(w: HWND) -> i32 {
    BOARD.with_borrow_mut(|s| {
        if s.open.is_some() {
            0
        } else {
            s.open = Some(w);
            1
        }
    })
}
pub(super) unsafe fn CloseClipboard() -> i32 {
    BOARD.with_borrow_mut(|s| s.open.take().is_some() as i32)
}
pub(super) unsafe fn EmptyClipboard() -> i32 {
    BOARD.with_borrow_mut(|s| {
        s.owner = s.open.unwrap();
        for h in s.data.values() {
            GlobalFree(*h);
        }
        s.data.clear();
        s.sequence = NEXT_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        1
    })
}
pub(super) unsafe fn SetClipboardData(id: u32, h: HANDLE) -> HANDLE {
    BOARD.with_borrow_mut(|s| {
        assert!(s.open.is_some());
        if let Some(old) = s.data.insert(id, h) {
            GlobalFree(old);
        }
        s.sequence = NEXT_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        h
    })
}
pub(super) unsafe fn GetClipboardData(id: u32) -> HANDLE {
    BOARD.with_borrow(|s| {
        assert!(s.open.is_some());
        s.data.get(&id).copied().unwrap_or(null_mut())
    })
}
pub(super) unsafe fn GetClipboardOwner() -> HWND {
    BOARD.with_borrow(|s| s.owner)
}
pub(super) unsafe fn GetClipboardSequenceNumber() -> u32 {
    BOARD.with_borrow(|s| s.sequence)
}
pub(super) unsafe fn CountClipboardFormats() -> i32 {
    BOARD.with_borrow(|s| s.data.len() as i32)
}
pub(super) unsafe fn IsClipboardFormatAvailable(id: u32) -> i32 {
    BOARD.with_borrow(|s| s.data.contains_key(&id) as i32)
}
pub(super) unsafe fn EnumClipboardFormats(id: u32) -> u32 {
    BOARD.with_borrow(|s| s.data.keys().copied().find(|&k| k > id).unwrap_or(0))
}
#[test]
fn first_screenshot_can_copy_into_an_empty_clipboard_at_sequence_zero() {
    use super::{publish_picture, read, Bitmap, Open, Write, DIB};
    BOARD.with_borrow_mut(|board| *board = Board::default());
    let owner = 1usize as HWND;
    let pixels = [9, 34, 56, 255];
    unsafe {
        let pending = Write::begin();
        assert_eq!(pending.sequence, 0);
        publish_picture(owner, None, Bitmap::new(1, 1, &pixels), Some(pending)).unwrap();
        assert_ne!(OpenClipboard(owner), 0);
        let _open = Open;
        assert_eq!(&read(DIB, 64).unwrap()[40..44], &pixels);
    }
    BOARD.with_borrow_mut(|board| *board = Board::default());
}

#[test]
fn first_screenshot_preserves_a_later_copy_and_distinguishes_busy_from_changed() {
    use super::{capture, publish, publish_picture, Bitmap, Open, Write};
    BOARD.with_borrow_mut(|board| *board = Board::default());
    let owner = 1usize as HWND;
    let image = || Bitmap::new(1, 1, &[8, 7, 6, 255]);
    unsafe {
        let pending = Write::begin();
        {
            assert_ne!(OpenClipboard(owner), 0);
            let _open = Open;
            assert_eq!(
                publish_picture(owner, None, image(), Some(pending)),
                Err("暂时无法打开剪贴板，请重试。")
            );
        }
        assert!(publish(owner, "稍后复制", false, || true));
        let written = GetClipboardSequenceNumber();
        assert_eq!(
            publish_picture(owner, None, image(), Some(pending)),
            Err("剪贴板已更新，请重新复制。")
        );
        // Simulate an unavailable sequence for a nonempty clipboard.
        BOARD.with_borrow_mut(|board| board.sequence = 0);
        assert!(publish_picture(owner, None, image(), Some(Write::begin())).is_err());
        BOARD.with_borrow_mut(|board| board.sequence = written);
        assert_eq!(capture(written, false).unwrap().0, "稍后复制");
    }
    BOARD.with_borrow_mut(|board| *board = Board::default());
}

#[test]
fn explicit_pin_chooses_a_public_image_even_with_a_caption_and_rejects_protected_data() {
    use super::{paste_image, photos, pin_image, publish, Open};
    use windows_sys::Win32::System::Memory::*;
    unsafe {
        let put = |format: u32, bytes: &[u8]| {
            let handle = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
            assert!(!handle.is_null());
            let bits = GlobalLock(handle);
            assert!(!bits.is_null());
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), bits.cast(), bytes.len());
            GlobalUnlock(handle);
            assert!(!SetClipboardData(format, handle).is_null());
        };
        let mut dib = vec![0; 124 + 8];
        for (at, n) in [
            (0, 124u32),
            (4, 2),
            (8, u32::MAX),
            (12, 0x200001),
            (16, 3),
            (40, 0xff0000),
            (44, 0xff00),
            (48, 0xff),
            (52, 0xff000000),
        ] {
            dib[at..at + 4].copy_from_slice(&n.to_le_bytes());
        }
        dib[124..].copy_from_slice(&[0, 0, 220, 255, 0, 240, 0, 0]);
        assert!(publish(null_mut(), "图注", false, || true));
        assert_ne!(OpenClipboard(null_mut()), 0);
        {
            let _guard = Open;
            put(
                RegisterClipboardFormatW(super::wide("PNG").as_ptr()),
                b"broken",
            );
            put(17, &dib);
            assert!(pin_image().is_err());
        }
        let before = GetClipboardSequenceNumber();
        assert!(paste_image().is_none());
        let photos::Raw::Dib(data) = pin_image().unwrap() else {
            panic!()
        };
        let encoded = photos::dib(&data).unwrap();
        let image = crate::todo::picture::decode_bounded(&encoded, 16, 16).unwrap();
        assert_eq!(image.2, [0, 0, 220, 255, 0, 0, 0, 0]);
        assert_eq!(GetClipboardSequenceNumber(), before);
        assert!(publish(null_mut(), "受保护", true, || true));
        assert_ne!(OpenClipboard(null_mut()), 0);
        {
            let _guard = Open;
            put(17, &dib);
        }
        assert!(pin_image().is_err());
        assert!(paste_image().is_none());
    }
}
#[test]
fn private_clipboard_selection_roundtrip() {
    use super::{
        capture, compatibility_pixels, copy_paths, decode_text, paste_image, photos, publish,
        publish_picture, read, suppressed, wide, with_copy, Bitmap, Open, SelectionCopy, Write,
        DIB, TEXT,
    };
    unsafe {
        let owner = CreateWindowExW(
            0,
            windows_sys::core::w!("EDIT"),
            wide("跨应用选中 👋").as_ptr(),
            WS_POPUP,
            0,
            0,
            240,
            40,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        );
        assert!(!owner.is_null());
        let original = "本地内容 📝";
        assert!(publish(owner, original, false, || true));
        assert_eq!(
            capture(GetClipboardSequenceNumber(), false).unwrap().0,
            original
        );
        let copy = || publish(owner, "跨应用选中 👋", false, || true);
        let hit = with_copy(owner, std::process::id(), None, || true, copy).unwrap();
        assert!(matches!(hit,SelectionCopy::Text(s) if s=="跨应用选中 👋"));
        let restored = GetClipboardSequenceNumber();
        assert!(suppressed(restored));
        assert_ne!(OpenClipboard(owner), 0);
        {
            let _guard = Open;
            assert_eq!(
                decode_text(&read(TEXT, 1024).unwrap()).as_deref(),
                Some(original)
            );
        }
        let current = GetClipboardSequenceNumber();
        assert!(!super::publish_private(
            owner,
            "过期请求",
            current.wrapping_add(1)
        ));
        assert_eq!(GetClipboardSequenceNumber(), current);
        assert!(super::publish_private(owner, "敏感测试", current));
        let secret = GetClipboardSequenceNumber();
        assert!(capture(secret, true).is_none());
        assert!(with_copy(
            owner,
            std::process::id(),
            None,
            || true,
            || panic!("must not send")
        )
        .is_err());
        let path =
            std::env::temp_dir().join(format!("mori-{}.txt", super::super::draft::id().unwrap()));
        std::fs::write(&path, b"fixture").unwrap();
        assert!(!copy_paths(
            owner,
            std::slice::from_ref(&path),
            Some(restored)
        ));
        assert_eq!(GetClipboardSequenceNumber(), secret);
        assert!(copy_paths(owner, std::slice::from_ref(&path), Some(secret)));
        assert!(IsClipboardFormatAvailable(15) != 0);
        std::fs::remove_file(path).unwrap();
        let mut png = Vec::new();
        let mut enc = png::Encoder::new(&mut png, 2, 2);
        enc.set_color(png::ColorType::Rgb);
        enc.write_header()
            .unwrap()
            .write_image_data(&[64; 12])
            .unwrap();
        let raw = compatibility_pixels(&png).unwrap();
        let superseded = Write::begin();
        let current = Write::begin();
        assert!(publish_picture(owner, Some(&png), None, Some(superseded)).is_err());
        publish_picture(
            owner,
            Some(&png),
            Bitmap::from_pixels(&raw),
            Some(current)
        ).unwrap();
        assert_ne!(IsClipboardFormatAvailable(DIB), 0);
        assert_ne!(OpenClipboard(owner), 0);
        {
            let _guard = Open;
            let pixels = read(DIB, 128).unwrap();
            assert_eq!(&pixels[4..12], &[2, 0, 0, 0, 254, 255, 255, 255]);
            assert_eq!(&pixels[40..44], &[64, 64, 64, 255]);
            assert!(photos::dib(&pixels).is_some());
        }
        assert!(
            matches!(paste_image(),Some(Ok(photos::Raw::Png(bytes))) if bytes.starts_with(&png))
        );
        let late = Write::begin();
        assert!(publish(owner, "稍后复制", false, || true));
        assert!(publish_picture(
            owner,
            Some(&png),
            Bitmap::from_pixels(&raw),
            Some(late)
        ).is_err());
        assert_eq!(
            capture(GetClipboardSequenceNumber(), false).unwrap().0,
            "稍后复制"
        );
        let mut alpha = Vec::new();
        let mut enc = png::Encoder::new(&mut alpha, 2, 1);
        enc.set_color(png::ColorType::Rgba);
        enc.write_header()
            .unwrap()
            .write_image_data(&[255, 0, 0, 128, 0, 0, 255, 0])
            .unwrap();
        let fallback = compatibility_pixels(&alpha).unwrap();
        assert_eq!(&fallback.2[..], &[127, 127, 255, 255, 255, 255, 255, 255]);
        let direct = Bitmap::straight(2, 1, &[0, 0, 255, 128, 255, 0, 0, 0]).unwrap();
        publish_picture(owner, None, Some(direct), None).unwrap();
        assert_ne!(OpenClipboard(owner), 0);
        {
            let _guard = Open;
            assert_eq!(&read(DIB, 128).unwrap()[40..48], &fallback.2);
        }
        DestroyWindow(owner);
        BOARD.with_borrow_mut(|board| *board = Board::default());
    }
}
