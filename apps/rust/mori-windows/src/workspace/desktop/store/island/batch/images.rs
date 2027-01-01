use super::super::super::super::link::gallery;
mod pdf_photo;
use super::*;
use crate::todo::picture::Pixels;
use windows::Win32::{
    Graphics::Imaging::*,
    System::Com::{
        CoCreateInstance, StructuredStorage::PROPBAG2, CLSCTX_INPROC_SERVER, STREAM_SEEK_END,
        STREAM_SEEK_SET,
    },
    UI::Shell::SHCreateMemStream,
};

fn png(mut p: Pixels) -> Result<Vec<u8>> {
    for pixel in p.2.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        let a = pixel[3] as u32;
        if a != 0 && a != 255 {
            for c in &mut pixel[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8
            }
        }
    }
    let mut data = vec![];
    {
        let mut encoder = png::Encoder::new(&mut data, p.0, p.1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .and_then(|mut e| e.write_image_data(&p.2))
            .map_err(|_| IMAGE)?;
    }
    Ok(data)
}
pub(super) fn qr(text: &str) -> Result<Vec<u8>> {
    let text = text.trim();
    if text.is_empty() {
        return Err("文字为空。");
    }
    let code = qrcode::QrCode::new(text.as_bytes()).map_err(|_| "文字太长，无法生成二维码。")?;
    let n = code.width();
    let scale = (768 / (n + 8)).clamp(4, 16);
    let edge = (n + 8) * scale;
    let mut pixels = vec![255; edge * edge * 4];
    for y in 0..n {
        for x in 0..n {
            if code[(x, y)] == qrcode::Color::Dark {
                for dy in 0..scale {
                    let start = (((y + 4) * scale + dy) * edge + (x + 4) * scale) * 4;
                    for px in pixels[start..start + scale * 4].chunks_exact_mut(4) {
                        px[..3].fill(0)
                    }
                }
            }
        }
    }
    png(Pixels(edge as u32, edge as u32, pixels))
}
fn dimensions(w: u32, h: u32, width: u32, height: u32) -> Result<(u32, u32)> {
    if (width == 0 && height == 0) || width.max(height) > 16384 {
        return Err("请检查图片尺寸。");
    }
    let ratio = match (width, height) {
        (0, _) => height as f64 / h as f64,
        (_, 0) => width as f64 / w as f64,
        _ => (width as f64 / w as f64).min(height as f64 / h as f64),
    };
    let adjust = |n: u32| ((n as f64 * ratio).round() as u32).max(1);
    let (w, h) = (adjust(w), adjust(h));
    if w.max(h) > 16384 || u64::from(w) * u64::from(h) > 12_000_000 {
        return Err(LARGE);
    }
    Ok((w, h))
}
unsafe fn scale(factory: &IWICImagingFactory, p: &Pixels, w: u32, h: u32) -> Option<Pixels> {
    let source = factory
        .CreateBitmapFromMemory(p.0, p.1, &GUID_WICPixelFormat32bppPBGRA, p.0 * 4, &p.2)
        .ok()?;
    let scaler = factory.CreateBitmapScaler().ok()?;
    scaler
        .Initialize(&source, w, h, WICBitmapInterpolationModeFant)
        .ok()?;
    let mut data = vec![0; (w * h * 4) as usize];
    scaler.CopyPixels(null(), w * 4, &mut data).ok()?;
    Some(Pixels(w, h, data))
}
fn flatten(p: &Pixels) -> Vec<u8> {
    let mut data = Vec::with_capacity((p.0 * p.1 * 3) as usize);
    for v in p.2.chunks_exact(4) {
        let bg = 255 - v[3];
        for i in 0..3 {
            data.push(v[i].saturating_add(bg))
        }
    }
    data
}
unsafe fn jpg(
    factory: &IWICImagingFactory,
    w: u32,
    h: u32,
    bgr: &[u8],
    quality: f32,
) -> Option<Vec<u8>> {
    use windows::core::{PWSTR, VARIANT};
    let stream = SHCreateMemStream(None)?;
    let encoder = factory
        .CreateEncoder(&GUID_ContainerFormatJpeg, null())
        .ok()?;
    encoder.Initialize(&stream, WICBitmapEncoderNoCache).ok()?;
    let (mut frame, mut options) = (None, None);
    encoder.CreateNewFrame(&mut frame, &mut options).ok()?;
    let (frame, options) = (frame?, options?);
    let mut name: Vec<_> = "ImageQuality\0".encode_utf16().collect();
    let property = PROPBAG2 {
        pstrName: PWSTR(name.as_mut_ptr()),
        ..Default::default()
    };
    options.Write(1, &property, &VARIANT::from(quality)).ok()?;
    frame.Initialize(&options).ok()?;
    frame.SetSize(w, h).ok()?;
    let mut format = GUID_WICPixelFormat24bppBGR;
    frame.SetPixelFormat(&mut format).ok()?;
    if format != GUID_WICPixelFormat24bppBGR {
        return None;
    }
    frame.WritePixels(h, w * 3, bgr).ok()?;
    frame.Commit().ok()?;
    encoder.Commit().ok()?;
    let mut len = 0;
    stream.Seek(0, STREAM_SEEK_END, Some(&mut len)).ok()?;
    if len == 0 || len > MAX as u64 {
        return None;
    }
    stream.Seek(0, STREAM_SEEK_SET, None).ok()?;
    let mut bytes = vec![0; len as usize];
    let mut read = 0;
    stream
        .Read(bytes.as_mut_ptr().cast(), len as u32, Some(&mut read))
        .ok()
        .ok()?;
    (read as u64 == len).then_some(bytes)
}
#[test]
fn camera_orientation_agrees_in_original_and_reduced_previews() {
    let _com = gallery::Apartment::new();
    let factory: IWICImagingFactory =
        unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }.unwrap();
    let mut source = Vec::new();
    for y in 0..48 {
        for x in 0..80 {
            let level = 24 + 64 * ((y / 24) * 2 + x / 40);
            source.extend_from_slice(&[level, level, level]);
        }
    }
    let jpeg = unsafe { jpg(&factory, 80, 48, &source, 0.96) }.unwrap();
    let expected = [
        [0, 1, 2, 3],
        [1, 0, 3, 2],
        [3, 2, 1, 0],
        [2, 3, 0, 1],
        [0, 2, 1, 3],
        [2, 0, 3, 1],
        [3, 1, 2, 0],
        [1, 3, 0, 2],
    ];
    for direction in 1..=9u8 {
        let mut data = jpeg[..2].to_vec();
        // One little-endian SHORT in an Exif APP1 segment.
        data.extend_from_slice(
            b"\xff\xe1\x00\x22Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0",
        );
        data.extend_from_slice(&[direction, 0, 0, 0, 0, 0, 0, 0]);
        data.extend_from_slice(&jpeg[2..]);
        if direction == 6 {
            let small = resize_source(&factory, &data, 24, 0).unwrap();
            assert_eq!((small.0, small.1), (24, 40));
            let root =
                std::env::temp_dir().join(format!("mori-orientation-{}", draft::id().unwrap()));
            fs::create_dir(&root).unwrap();
            let a = root.join("portrait.jpg");
            let b = root.join("wide.jpg");
            fs::write(&a, &data).unwrap();
            fs::write(&b, &jpeg).unwrap();
            let job = Call::new("fixture".into(), 1, Arc::new(AtomicBool::new(true)), false);
            let inputs = [
                Input {
                    path: a.clone(),
                    sha: digest(&data).unwrap(),
                },
                Input {
                    path: b.clone(),
                    sha: digest(&jpeg).unwrap(),
                },
            ];
            let joined = stitch(&factory, &job, &inputs);
            let saved = fs::read(&a).unwrap();
            fs::remove_file(a).unwrap();
            fs::remove_file(b).unwrap();
            fs::remove_dir(root).unwrap();
            assert_eq!(saved, data);
            let assembled = gallery::decode_file(&joined.unwrap(), 256).unwrap();
            assert_eq!((assembled.0, assembled.1), (80, 128));
        }
        for edge in [80, 40] {
            let Pixels(w, h, bytes) =
                gallery::decode_preview(&data, 128, 10_000, edge, 10_000).unwrap();
            let flip = (5..=8).contains(&direction);
            assert_eq!(
                (w, h),
                if flip {
                    (edge * 3 / 5, edge)
                } else {
                    (edge, edge * 3 / 5)
                },
                "orientation {direction}"
            );
            let labels = [(1, 1), (3, 1), (1, 3), (3, 3)].map(|(x, y)| {
                let index = ((h * y / 4 * w + w * x / 4) * 4) as usize;
                assert_eq!(bytes[index + 3], 255);
                bytes[index] / 64
            });
            let k = if direction > 8 {
                0
            } else {
                direction as usize - 1
            };
            assert_eq!(labels, expected[k], "direction {direction}, size {edge}");
        }
    }
}
#[test]
fn resize_large_camera_frame_respects_requested_bounds_and_original() {
    let _com = gallery::Apartment::new();
    let factory: IWICImagingFactory =
        unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }.unwrap();
    // A 1-bit BMP exercises a 12.3 MP input without allocating an RGB source.
    let (w, h) = (4096u32, 3008u32);
    let mut file = vec![0; 62 + (w * h / 8) as usize];
    let len = file.len() as u32;
    file[..2].copy_from_slice(b"BM");
    for (offset, value) in [
        (2, len),
        (10, 62),
        (14, 40),
        (18, w),
        (22, h),
        (26, 0x10001),
        (34, w * h / 8),
        (46, 2),
    ] {
        file[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    file[58..61].fill(255);
    file[62..].fill(0xaa);
    let p = resize_source(&factory, &file, 512, 0).unwrap();
    assert_eq!((p.0, p.1, p.2.len()), (512, 376, 512 * 376 * 4));
    assert!(p.2.chunks_exact(4).all(|c| c[3] == 255));
    assert!(resize_source(&factory, &file, 4096, 0).is_err());
    assert!(file[62..].iter().all(|p| *p == 0xaa));
}

fn photo(f: &Input) -> Result<Pixels> {
    gallery::decode_file(&f.read(MAX)?, 16384).ok_or(IMAGE)
}
fn display_size(factory: &IWICImagingFactory, bytes: &[u8]) -> Result<(u32, u32)> {
    let (w, h, direction) = image_info(factory, bytes)?;
    Ok(if direction >= 5 { (h, w) } else { (w, h) })
}
fn image_info(factory: &IWICImagingFactory, bytes: &[u8]) -> Result<(u32, u32, u16)> {
    let direction;
    let (mut w, mut h) = (0u32, 0u32);
    unsafe {
        let stream = factory.CreateStream().map_err(|_| IMAGE)?;
        stream.InitializeFromMemory(bytes).map_err(|_| IMAGE)?;
        let decoder = factory
            .CreateDecoderFromStream(&stream, null(), WICDecodeMetadataCacheOnDemand)
            .map_err(|_| IMAGE)?;
        let frame = decoder.GetFrame(0).map_err(|_| IMAGE)?;
        frame.GetSize(&mut w, &mut h).map_err(|_| IMAGE)?;
        direction = gallery::orientation(&frame, bytes);
    }
    if w == 0 || h == 0 || w.max(h) > 32768 || u64::from(w) * u64::from(h) > 64_000_000 {
        return Err(IMAGE);
    }

    Ok((w, h, direction))
}
fn resize_source(
    factory: &IWICImagingFactory,
    bytes: &[u8],
    width: u32,
    height: u32,
) -> Result<Pixels> {
    let (sw, sh) = display_size(factory, bytes)?;
    let (w, h) = dimensions(sw, sh, width, height)?;
    // Let WIC downsample before converting a large sensor frame to BGRA.
    let p = gallery::decode_preview(bytes, 32768, 64_000_000, w.max(h), 12_000_000).ok_or(IMAGE)?;
    if (w, h) == (p.0, p.1) {
        return Ok(p);
    }
    unsafe { scale(factory, &p, w, h) }.ok_or(IMAGE)
}
fn stitch(factory: &IWICImagingFactory, job: &Call, files: &[Input]) -> Result<Vec<u8>> {
    if files.len() < 2 {
        return Err("请至少选择两张图片。");
    }
    let mut sizes = vec![];
    let (mut width, mut height) = (0u32, 0u32);
    for f in files {
        job.check_job()?;
        let bytes = f.read(MAX)?;
        let (w, h) = display_size(factory, &bytes)?;
        width = width.max(w);
        height += h;
        if u64::from(width) * u64::from(height) > 12_000_000 || height > 16384 {
            return Err(LARGE);
        }
        sizes.push((w, h))
    }
    let mut pixels = vec![0; (width * height * 4) as usize];
    let mut top = 0;
    for (f, (w, h)) in files.iter().zip(sizes) {
        job.check_job()?;
        let p = photo(f)?;
        if (p.0, p.1) != (w, h) {
            return Err(INVALID_FILE);
        }
        for (y, line) in p.2.chunks_exact(w as usize * 4).enumerate() {
            let start = ((top + y as u32) * width + (width - w) / 2) as usize * 4;
            pixels[start..start + line.len()].copy_from_slice(line)
        }
        top += h
    }
    png(Pixels(width, height, pixels))
}
fn compress(
    job: &Call,
    factory: &IWICImagingFactory,
    mut p: Pixels,
    target: usize,
) -> Result<Vec<u8>> {
    loop {
        job.check_job()?;
        let bytes = flatten(&p);
        let encode = |quality: i32| {
            job.check_job()?;
            unsafe { jpg(factory, p.0, p.1, &bytes, quality as f32 / 100.) }.ok_or(IMAGE)
        };
        // Test both ends first. If even the smallest encoding is too large
        // there is no need to encode this resolution five more times.
        let high = encode(94)?;
        if high.len() <= target {
            return Ok(high);
        }
        drop(high);
        let mut best = encode(42)?;
        if best.len() <= target {
            let (mut low, mut high) = (43, 93);
            while low <= high {
                let q = (low + high) / 2;
                let next = encode(q)?;
                if next.len() <= target {
                    best = next;
                    low = q + 1;
                } else {
                    high = q - 1;
                }
            }
            return Ok(best);
        }
        drop(best);
        drop(bytes);
        job.check_job()?;
        if p.0.max(p.1) <= 64 {
            return Err(LARGE);
        }
        let (w, h) = dimensions(p.0, p.1, (p.0 * 3 / 4).max(1), (p.1 * 3 / 4).max(1))?;
        p = unsafe { scale(factory, &p, w, h) }.ok_or(IMAGE)?;
    }
}
pub(super) fn process(job: &Call, root: &Path, files: &[Input], out: &mut Output) -> Result<()> {
    let _com = gallery::Apartment::new();
    let factory: IWICImagingFactory =
        unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
            .map_err(|_| IMAGE)?;
    let a = &job.args;
    let tool = text(a, "tool");
    if files.iter().any(|f| {
        !matches!(
            f.ext().to_ascii_lowercase().as_str(),
            "jpg" | "jpeg" | "bmp" | "png"
        )
    }) {
        return Err(IMAGE);
    }
    match tool {
        "stitch" => {
            return out.add(
                root,
                &format!("{} 长图", files[0].stem()),
                "png",
                &stitch(&factory, job, files)?,
            )
        }
        "imagePdf" => {
            return out.add(
                root,
                text(a, "name").trim(),
                "pdf",
                &pdf(job, &factory, files)?,
            )
        }
        _ => {}
    }
    for f in files {
        job.check_job()?;
        let mut stem = f.stem().to_owned();
        let number = |key: &str| {
            a[key]
                .as_u64()
                .and_then(|v| u32::try_from(v).ok())
                .ok_or("请检查图片参数。")
        };
        if tool == "compress" {
            let kb = number("kilobytes")?;
            if !matches!(kb, 100 | 200 | 500 | 1024 | 2048) {
                return Err(LARGE);
            }
            let p = gallery::decode_preview(&f.read(MAX)?, 32768, 64_000_000, 16384, 12_000_000)
                .ok_or(IMAGE)?;
            out.add(
                root,
                &format!("{stem} {kb}KB"),
                "jpg",
                &compress(job, &factory, p, kb as usize * 1024)?,
            )?;
            continue;
        }
        let p = if tool == "resize" {
            let p = resize_source(&factory, &f.read(MAX)?, number("width")?, number("height")?)?;
            stem.push_str(&format!(" {}×{}", p.0, p.1));
            p
        } else {
            photo(f)?
        };
        job.check_job()?;
        if tool == "jpg"
            || tool == "resize" && matches!(f.ext().to_ascii_lowercase().as_str(), "jpg" | "jpeg")
        {
            let data = unsafe { jpg(&factory, p.0, p.1, &flatten(&p), 0.94) }.ok_or(IMAGE)?;
            out.add(root, &stem, "jpg", &data)?
        } else {
            out.add(root, &stem, "png", &png(p)?)?
        }
    }
    Ok(())
}
// One image XObject per page, with no temporary decoded image files.
fn pdf(job: &Call, factory: &IWICImagingFactory, files: &[Input]) -> Result<Vec<u8>> {
    let mut doc = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offsets = vec![];
    fn object(d: &mut Vec<u8>, offsets: &mut Vec<usize>, body: String) {
        offsets.push(d.len());
        writeln!(d, "{} 0 obj\n{body}", offsets.len()).unwrap();
    }
    object(
        &mut doc,
        &mut offsets,
        "<< /Type /Catalog /Pages 2 0 R >>\nendobj".into(),
    );
    let kids = (0..files.len())
        .map(|i| format!("{} 0 R ", 3 + i * 3))
        .collect::<String>();
    object(
        &mut doc,
        &mut offsets,
        format!(
            "<< /Type /Pages /Count {} /Kids [{kids}] >>\nendobj",
            files.len()
        ),
    );
    for file in files {
        job.check_job()?;
        let page =
            pdf_photo::prepare(job, factory, file.read(MAX)?, MAX.saturating_sub(doc.len()))?;
        let (pw, ph, matrix) = page.geometry();
        let (w, h, filter) = (page.w, page.h, page.filter);
        job.check_job()?;
        let image = offsets.len() + 3;
        object(&mut doc,&mut offsets,format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw} {ph}] /Resources << /XObject << /I {image} 0 R >> >> /Contents {} 0 R >>\nendobj",image-1));
        let draw = format!("q {matrix} cm /I Do Q");
        object(
            &mut doc,
            &mut offsets,
            format!(
                "<< /Length {} >>\nstream\n{draw}\nendstream\nendobj",
                draw.len()
            ),
        );
        let bytes = page.bytes;
        object(&mut doc,&mut offsets,format!("<< /Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /{filter} /Length {} >>\nstream",bytes.len()));
        if doc.len() + bytes.len() + 18 > MAX {
            return Err(LARGE);
        }
        doc.extend_from_slice(&bytes);
        doc.extend_from_slice(b"\nendstream\nendobj\n");
    }
    let xref = doc.len();
    let count = offsets.len() + 1;
    writeln!(doc, "xref\n0 {count}\n0000000000 65535 f ").unwrap();
    for pos in offsets {
        writeln!(doc, "{pos:010} 00000 n ").unwrap()
    }
    writeln!(
        doc,
        "trailer\n<< /Size {count} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF"
    )
    .unwrap();
    if doc.len() > MAX {
        return Err(LARGE);
    }
    Ok(doc)
}
