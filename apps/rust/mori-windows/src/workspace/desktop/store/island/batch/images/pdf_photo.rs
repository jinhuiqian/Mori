//! Embed ordinary, single-scan JPEG photos without re-encoding them. Only
//! image markers enter the PDF. Other image types use the decoded RGB path.
use super::*;
use flate2::{write::ZlibEncoder, Compression};

pub(super) struct Page {
    pub w: u32,
    pub h: u32,
    pub filter: &'static str,
    pub bytes: Vec<u8>,
    direction: u16,
}
impl Page {
    pub fn geometry(&self) -> (f32, f32, String) {
        let (w, h) = if self.direction >= 5 {
            (self.h, self.w)
        } else {
            (self.w, self.h)
        };
        let ratio = 0.75f32.min(14400. / w.max(h) as f32);
        let (x, y) = (w as f32 * ratio, h as f32 * ratio);
        // PDF uses an upward y axis. Invert the sensor transform when
        // placing the compressed pixels in the oriented page rectangle.
        let matrix = match self.direction {
            2 => format!("-{x} 0 0 {y} {x} 0"),
            3 => format!("-{x} 0 0 -{y} {x} {y}"),
            4 => format!("{x} 0 0 -{y} 0 {y}"),
            5 => format!("0 -{y} -{x} 0 {x} {y}"),
            6 => format!("0 -{y} {x} 0 0 {y}"),
            7 => format!("0 {y} {x} 0 0 0"),
            8 => format!("0 {y} -{x} 0 {x} 0"),
            _ => format!("{x} 0 0 {y} 0 0"),
        };
        (x, y, matrix)
    }
}

// Only accept the ordinary three-component, eight-bit sequential layout.
// First validate the entire marker structure. APPn, comments, embedded
// thumbnails and trailing bytes are never carried across. WIC remains the
// decoder and checks the image itself before we use the copied scan.
fn scan_ranges(data: &[u8], w: u32, h: u32) -> Option<Vec<std::ops::Range<usize>>> {
    if !data.starts_with(&[255, 216]) {
        return None;
    }
    let mut copy = Vec::new();
    let mut p = 2;
    let mut frame = false;
    for _ in 0..128 {
        let begin = p;
        if *data.get(p)? != 255 {
            return None;
        }
        let code = *data.get(p + 1)?;
        let n = u16::from_be_bytes([*data.get(p + 2)?, *data.get(p + 3)?]) as usize;
        if n < 2 {
            return None;
        }
        p += n + 2;
        let body = data.get(begin + 4..p)?;
        match code {
            // Preserve nonstandard colour profiles through the existing
            // decoder rather than guessing the PDF colour transform.
            0xe2 if body.starts_with(b"ICC_PROFILE") => return None,
            0xee if body.starts_with(b"Adobe") => return None,
            0xe0..=0xef | 0xfe => continue,
            0xc0 if !frame => {
                if body.len() != 15
                    || body[0] != 8
                    || body[5] != 3
                    || [body[6], body[9], body[12]] != [1, 2, 3]
                    || u16::from_be_bytes([body[1], body[2]]) as u32 != h
                    || u16::from_be_bytes([body[3], body[4]]) as u32 != w
                {
                    return None;
                }
                frame = true;
            }
            0xdb | 0xc4 | 0xdd => {}
            0xda if frame => {
                if body.len() != 10
                    || [body[0], body[1], body[3], body[5]] != [3, 1, 2, 3]
                    || body[7..] != [0, 63, 0]
                {
                    return None;
                }
                let entropy = p;
                while let Some(i) = data.get(p..)?.iter().position(|&b| b == 255) {
                    p += i;
                    match *data.get(p + 1)? {
                        0 | 0xd0..=0xd7 => p += 2,
                        0xd9 if p > entropy => {
                            copy.push(begin..p + 2);
                            return Some(copy);
                        }
                        _ => return None,
                    }
                }
                return None;
            }
            _ => return None,
        }
        copy.push(begin..p);
    }
    None
}

pub(super) fn prepare(
    job: &Call,
    factory: &IWICImagingFactory,
    mut source: Vec<u8>,
    budget: usize,
) -> Result<Page> {
    if source.starts_with(&[255, 216]) {
        let (w, h, direction) = image_info(factory, &source)?;
        if let Some(ranges) = scan_ranges(&source, w, h) {
            job.check_job()?;
            let total = 2 + ranges.iter().map(|r| r.len()).sum::<usize>();
            if total > budget {
                return Err(LARGE);
            }
            gallery::decode_preview(&source, 32768, 64_000_000, 96, 96 * 96).ok_or(IMAGE)?;
            let mut to = 2;
            for span in ranges {
                let n = span.len();
                source.copy_within(span, to);
                to += n;
            }
            source.truncate(to);
            return Ok(Page {
                w,
                h,
                direction,
                filter: "DCTDecode",
                bytes: source,
            });
        }
    }
    let pixels = gallery::decode_file(&source, 16384).ok_or(IMAGE)?;
    drop(source);
    let mut stream = ZlibEncoder::new(Vec::new(), Compression::fast());
    let mut rgb = vec![0u8; 3 * 16_384];
    for chunk in pixels.2.chunks(4 * 16_384) {
        job.check_job()?;
        for (bgra, dst) in chunk.chunks_exact(4).zip(rgb.chunks_exact_mut(3)) {
            let white = 255 - bgra[3];
            for c in 0..3 {
                dst[c] = bgra[2 - c].saturating_add(white);
            }
        }
        stream
            .write_all(&rgb[..chunk.len() / 4 * 3])
            .map_err(|_| WRITE)?;
        if stream.get_ref().len() > budget {
            return Err(LARGE);
        }
    }
    let bytes = stream.finish().map_err(|_| WRITE)?;
    if bytes.len() > budget {
        return Err(LARGE);
    }
    Ok(Page {
        w: pixels.0,
        h: pixels.1,
        filter: "FlateDecode",
        direction: 1,
        bytes,
    })
}

#[test]
fn photo_pdf_keeps_all_display_directions_without_carrying_private_metadata() {
    let _com = gallery::Apartment::new();
    let factory: IWICImagingFactory =
        unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }.unwrap();
    let mut colors = vec![];
    for y in 0..160 {
        for x in 0..256 {
            let base = [
                [25u8, 30, 211],
                [53, 198, 30],
                [219, 52, 12],
                [10, 215, 218],
            ][(y / 80) * 2 + x / 128];
            colors.extend_from_slice(&base.map(|v| v + ((x * 11 + y * 7) % 20) as u8));
        }
    }
    let jpeg = unsafe { jpg(&factory, 256, 160, &colors, 0.91) }.unwrap();
    let root = std::env::temp_dir().join(format!("mori-photo-pages-{}", draft::id().unwrap()));
    fs::create_dir(&root).unwrap();
    let job = Call::new("fixture".into(), 1, Arc::new(AtomicBool::new(true)), false);
    let mut files = vec![];
    let mut frames = vec![];
    let corners = |img: &Pixels| {
        [(1u32, 1u32), (3, 1), (1, 3), (3, 3)].map(|(x, y)| {
            let n = ((img.1 * y / 4 * img.0 + img.0 * x / 4) * 4) as usize;
            [img.2[n] > 120, img.2[n + 1] > 120, img.2[n + 2] > 120]
        })
    };
    for direction in 1..=8u8 {
        let mut file = jpeg[..2].to_vec();
        file.extend_from_slice(
            b"\xff\xe1\x00\x22Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0",
        );
        file.extend_from_slice(&[direction, 0, 0, 0, 0, 0, 0, 0]);
        file.extend_from_slice(b"\xff\xfe\x00\x0aprivate!");
        file.extend_from_slice(&jpeg[2..]);
        file.extend_from_slice(b"private!");
        let sample = gallery::decode_file(&file, 500).unwrap();
        frames.push(corners(&sample));
        let path = root.join(format!("photo-{direction}.jpg"));
        fs::write(&path, &file).unwrap();
        files.push(Input {
            path,
            sha: digest(&file).unwrap(),
        });
    }
    let path = root.join("transparency.png");
    let transparent = png(Pixels(68, 32, vec![0; 68 * 32 * 4])).unwrap();
    fs::write(&path, &transparent).unwrap();
    files.push(Input {
        path,
        sha: digest(&transparent).unwrap(),
    });
    let data = pdf(&job, &factory, &files);
    for f in &files {
        fs::remove_file(&f.path).unwrap();
    }
    fs::remove_dir(root).unwrap();
    let data = data.unwrap();
    assert!(!data.windows(8).any(|v| v == b"private!"));
    assert!(!data.windows(4).any(|v| v == b"Exif"));
    assert_eq!(data.windows(10).filter(|v| *v == b"/DCTDecode").count(), 8);
    let parsed = lopdf::Document::load_mem(&data).unwrap();
    assert_eq!(parsed.get_pages().len(), 9);
    for i in 0..=8u32 {
        let documents::Content::Pdf { image, pages, .. } =
            documents::inspect("合并.pdf", &data, i).unwrap()
        else {
            panic!()
        };
        assert_eq!(pages, 9);
        if i < 8 {
            assert_eq!(image.0 < image.1, i >= 4);
            assert_eq!(corners(&image), frames[i as usize], "page {}", i + 1);
        } else {
            assert_eq!(corners(&image), [[true; 3]; 4]);
        }
    }
    assert!(scan_ranges(&jpeg[..jpeg.len() - 2], 256, 160).is_none());
    assert!(scan_ranges(&jpeg, 160, 256).is_none());
    let mut baseline_bytes = 0usize;
    for _ in 0..8 {
        let mut baseline = ZlibEncoder::new(vec![], Compression::fast());
        let image = gallery::decode_file(&jpeg, 500).unwrap();
        let rgb = image
            .2
            .chunks_exact(4)
            .flat_map(|v| [v[2], v[1], v[0]])
            .collect::<Vec<_>>();
        baseline.write_all(&rgb).unwrap();
        baseline_bytes += baseline.finish().unwrap().len();
    }
    println!(
        "nine-page sample {} bytes, prior eight RGB payloads {} bytes",
        data.len(),
        baseline_bytes
    );
}
