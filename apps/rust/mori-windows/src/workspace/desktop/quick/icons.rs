//! Shell image extraction is restricted to visible, catalogued destinations.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::ptr::null_mut;
use windows_sys::Win32::Graphics::Gdi::*;
pub(crate) unsafe fn icon(path: &Path) -> Option<String> {
    shell_image(path, false)
}
// Resolve by type only. Do not pass a private file name to the shell, or
// invoke a thumbnail provider for every document in a column.
pub(crate) unsafe fn extension_image(ext: &str) -> Option<String> {
    use windows_sys::Win32::{
        Storage::FileSystem::FILE_ATTRIBUTE_NORMAL,
        UI::{
            Shell::{
                SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_USEFILEATTRIBUTES,
            },
            WindowsAndMessaging::{DestroyIcon, DrawIconEx, DI_NORMAL},
        },
    };
    if ext.len() > 64
        || (!ext.is_empty() && !ext.starts_with('.'))
        || ext.contains(['/', '\\', ':', '\0'])
    {
        return None;
    }
    let name: Vec<u16> = format!("file{ext}").encode_utf16().chain([0]).collect();
    let mut image = crate::graphics::Buffer::alloc(32, 32).ok()?;
    let mut info: SHFILEINFOW = std::mem::zeroed();
    if SHGetFileInfoW(
        name.as_ptr(),
        FILE_ATTRIBUTE_NORMAL,
        &mut info,
        std::mem::size_of::<SHFILEINFOW>() as u32,
        SHGFI_ICON | SHGFI_LARGEICON | SHGFI_USEFILEATTRIBUTES,
    ) == 0
        || info.hIcon.is_null()
    {
        return None;
    }
    image.pixels().fill(0);
    let ok = DrawIconEx(image.dc, 0, 0, info.hIcon, 32, 32, 0, null_mut(), DI_NORMAL);
    DestroyIcon(info.hIcon);
    if ok == 0 || !image.pixels().chunks_exact(4).any(|p| p[3] > 0) {
        return None;
    }
    encode(32, 32, image.pixels().to_vec())
}
pub(crate) unsafe fn shelf_image(path: &Path) -> Option<String> {
    if !super::super::disk::scan::plain_path(path) {
        return None;
    }
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let image = matches!(
        ext.as_str(),
        "png"
            | "jpg"
            | "jpeg"
            | "bmp"
            | "gif"
            | "webp"
            | "tif"
            | "tiff"
            | "heic"
            | "avif"
            | "svg"
            | "ico"
    );
    let video = matches!(
        ext.as_str(),
        "mp4" | "mov" | "avi" | "webm" | "mkv" | "m4v" | "wmv"
    );
    if image {
        if let Some(crate::todo::picture::Pixels(w, h, bytes)) = store::bounded(path, 24 << 20)
            .ok()
            .and_then(|bytes| link::gallery::decode_fit(&bytes, 16384, 48_000_000, 112))
        {
            return encode(w as i32, h as i32, bytes);
        }
    }
    if cfg!(test) {
        return None;
    }
    if image || video {
        if let Some(thumbnail) = shell_image(path, true) {
            return Some(thumbnail);
        }
    }
    icon(path)
}
unsafe fn shell_image(path: &Path, thumbnail: bool) -> Option<String> {
    let crate::todo::picture::Pixels(w, h, data) = shell_pixels(path, thumbnail)?;
    encode(w as i32, h as i32, data)
}
pub(in super::super) fn video_thumbnail(path: &Path) -> Option<crate::todo::picture::Pixels> {
    if !disk::scan::plain_path(path) || !documents::regular(path) {
        return None;
    }
    unsafe { shell_pixels(path, true) }
}
unsafe fn shell_pixels(path: &Path, thumbnail: bool) -> Option<crate::todo::picture::Pixels> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::{
        Foundation::SIZE,
        UI::Shell::{
            IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_ICONONLY,
            SIIGBF_THUMBNAILONLY,
        },
    };
    let path = path
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect::<Vec<_>>();
    let item: IShellItemImageFactory =
        SHCreateItemFromParsingName(windows::core::PCWSTR(path.as_ptr()), None).ok()?;
    let side = if thumbnail { 112 } else { 48 };
    let image = item
        .GetImage(
            SIZE { cx: side, cy: side },
            if thumbnail {
                SIIGBF_THUMBNAILONLY
            } else {
                SIIGBF_ICONONLY
            },
        )
        .ok()?;
    struct Bitmap(HBITMAP);
    impl Drop for Bitmap {
        fn drop(&mut self) {
            unsafe {
                DeleteObject(self.0);
            }
        }
    }
    let image = Bitmap(image.0);
    let mut meta: BITMAP = std::mem::zeroed();
    if GetObjectW(
        image.0,
        std::mem::size_of::<BITMAP>() as i32,
        (&mut meta as *mut BITMAP).cast(),
    ) == 0
    {
        return None;
    }
    let (w, h) = (meta.bmWidth, meta.bmHeight);
    if !(1..=128).contains(&w) || !(1..=128).contains(&h) {
        return None;
    }
    let mut info: BITMAPINFO = std::mem::zeroed();
    info.bmiHeader = BITMAPINFOHEADER {
        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: w,
        biHeight: -h,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        ..std::mem::zeroed()
    };
    let mut data = vec![0u8; (w * h * 4) as usize];
    let dc = CreateCompatibleDC(null_mut());
    if dc.is_null() {
        return None;
    }
    let n = GetDIBits(
        dc,
        image.0,
        0,
        h as u32,
        data.as_mut_ptr().cast(),
        &mut info,
        DIB_RGB_COLORS,
    );
    DeleteDC(dc);
    if n != h {
        return None;
    }
    if thumbnail && data.chunks_exact(4).all(|p| p[3] == 0) {
        for px in data.chunks_exact_mut(4) {
            px[3] = 255;
        }
    }
    Some(crate::todo::picture::Pixels(w as _, h as _, data))
}
pub(crate) fn encode(w: i32, h: i32, mut data: Vec<u8>) -> Option<String> {
    for px in data.chunks_exact_mut(4) {
        px.swap(0, 2);
        let a = px[3] as u32;
        if (1..255).contains(&a) {
            for ch in &mut px[..3] {
                *ch = ((*ch as u32 * 255 + a / 2) / a).min(255) as u8
            }
        }
    }
    let mut buf = vec![];
    let mut writer = png::Encoder::new(&mut buf, w as u32, h as u32);
    writer.set_color(png::ColorType::Rgba);
    writer.set_compression(png::Compression::Fast);
    writer.write_header().ok()?.write_image_data(&data).ok()?;
    Some(STANDARD.encode(buf))
}
pub(super) fn request(call: Call, apps: &BTreeMap<String, directory::Entry>) {
    let targets = call.request["arguments"]["ids"]
        .as_array()
        .into_iter()
        .flatten()
        .take(24)
        .filter_map(|id| {
            apps.get_key_value(id.as_str()?)
                .filter(|(_, e)| e.kind != "setting")
                .map(|(i, p)| (i.clone(), p.path.clone()))
        })
        .collect::<Vec<_>>();
    let c = Arc::new(call);
    let worker = c.clone();
    if std::thread::Builder::new()
        .name("mori-visible-icons".into())
        .spawn(move || {
            let _com = link::gallery::Apartment::new();
            let mut images = json!({});
            for (id, path) in targets {
                if !worker.live() {
                    return;
                }
                if let Some(data) = unsafe { icon(&path) } {
                    images[id] = Value::String(data)
                }
            }
            worker.finish(ok(images))
        })
        .is_err()
    {
        c.finish(Err(UNKNOWN))
    }
}
