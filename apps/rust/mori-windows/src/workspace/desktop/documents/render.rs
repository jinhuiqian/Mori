//! Preview only. Never dispatch a viewer, evaluate worksheet formulae or
//! extract a package to disk. Decode on a worker, never in the paint loop.
use super::{office, Result};
use crate::todo::picture::Pixels;
use mori_workspace::document::records;
use windows::{
    core::{factory, Interface, RuntimeName},
    Data::Pdf::{IPdfDocumentStatics, PdfDocument, PdfPageRenderOptions},
    Foundation::IAsyncOperation,
    Storage::Streams::IRandomAccessStream,
    Win32::{
        System::{
            Com::STREAM_SEEK_SET,
            WinRT::{CreateRandomAccessStreamOverStream, IActivationFactory, BSOS_DEFAULT},
        },
        UI::Shell::SHCreateMemStream,
    },
};
// Preview jobs run in short-lived apartments. A process-wide cached
// activation factory may outlive the apartment that created it.
pub(super) fn activate<T: RuntimeName + Interface>() -> Option<T> {
    let local = factory::<T, IActivationFactory>().ok()?;
    unsafe { local.ActivateInstance().ok()?.cast().ok() }
}
pub(in super::super) enum Content {
    Picture(Pixels),
    Text {
        value: std::sync::Arc<str>,
        table: Option<Vec<Vec<String>>>,
        excerpt: bool,
    },
    Pdf {
        image: Pixels,
        page: u32,
        pages: u32,
    },
}
fn extension(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(_, s)| s.to_ascii_lowercase())
        .unwrap_or_default()
}
pub(in super::super) fn previewable(name: &str) -> bool {
    matches!(
        extension(name).as_str(),
        "txt"
            | "md"
            | "markdown"
            | "csv"
            | "tsv"
            | "log"
            | "json"
            | "xml"
            | "yaml"
            | "yml"
            | "docx"
            | "xlsx"
            | "pptx"
            | "pdf"
            | "png"
            | "jpg"
            | "jpeg"
            | "webp"
            | "bmp"
            | "gif"
            | "heic"
            | "heif"
            | "avif"
    )
}
pub(in super::super) fn inspect(name: &str, bytes: &[u8], page: u32) -> Result<Content> {
    let _runtime = super::super::link::gallery::Apartment::new();
    let ext = extension(name);
    match ext.as_str() {
        "docx" | "pptx" | "xlsx" => {
            let value =
                office::excerpt(bytes, &ext).ok_or("没有可显示的节选，请用文件所属的应用查看。")?;
            Ok(Content::Text {
                table: records(&value, &ext),
                value: value.into(),
                excerpt: true,
            })
        }
        "pdf" if bytes.len() <= 20 << 20 => {
            pdf(bytes, page).ok_or("无法预览 PDF，请用默认应用打开。")
        }
        "pdf" => Err("仅预览 20 MB 以内的 PDF。"),
        "txt" | "md" | "markdown" | "csv" | "tsv" | "log" | "json" | "yaml" | "yml" | "xml" => {
            let (text, truncated) =
                decode_text(bytes, 64 << 10, &ext).ok_or("未能识别文本编码。")?;
            Ok(Content::Text {
                table: if truncated {
                    None
                } else {
                    records(&text, &ext)
                },
                value: text.into(),
                excerpt: truncated,
            })
        }
        _ if previewable(name) => {
            let img = super::super::link::gallery::decode_fit(bytes, 32768, 64_000_000, 3456)
                .ok_or("此图片格式暂时无法预览。")?;
            Ok(Content::Picture(img))
        }
        _ => Err("此文件请用默认应用打开。"),
    }
}
// Legacy Windows spreadsheets may contain GBK or GB18030 text. Never
// reinterpret a BOM, structured configuration, or arbitrary binary bytes.
fn legacy_chinese(input: &[u8], truncated: bool) -> Option<String> {
    use windows_sys::Win32::Globalization::{MultiByteToWideChar, MB_ERR_INVALID_CHARS};
    let mut n = 0;
    while n < input.len() {
        let ch = input[n];
        if ch <= 0x7f {
            n += 1;
            continue;
        }
        if !(0x81..=0xfe).contains(&ch) {
            return None;
        }
        let span = if input.get(n + 1).is_some_and(u8::is_ascii_digit) {
            4
        } else {
            2
        };
        if n + span > input.len() {
            if !truncated {
                return None;
            }
            break;
        }
        n += span;
    }
    if n == 0 {
        return None;
    }
    let mut dst = vec![0u16; n];
    let count = unsafe {
        MultiByteToWideChar(
            54936,
            MB_ERR_INVALID_CHARS,
            input.as_ptr(),
            n as i32,
            dst.as_mut_ptr(),
            dst.len() as i32,
        )
    };
    if count <= 0 {
        return None;
    }
    let text = String::from_utf16(&dst[..count as usize]).ok()?;
    if !text.chars().any(|ch| matches!(ch, '\u{3400}'..='\u{9fff}'))
        || text
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\t' | '\r' | '\n'))
    {
        return None;
    }
    Some(text)
}

fn decode_text(data: &[u8], limit: usize, ext: &str) -> Option<(String, bool)> {
    let bytes = &data[..data.len().min(limit)];
    let truncated = data.len() > bytes.len();
    let text = if bytes.starts_with(b"\xff\xfe") || bytes.starts_with(b"\xfe\xff") {
        if bytes.len() % 2 != 0 && !truncated {
            return None;
        }
        let le = bytes[0] == 255;
        let mut words: Vec<_> = bytes[2..]
            .chunks_exact(2)
            .map(|v| {
                if le {
                    u16::from_le_bytes([v[0], v[1]])
                } else {
                    u16::from_be_bytes([v[0], v[1]])
                }
            })
            .collect();
        if truncated && matches!(words.last(), Some(0xd800..=0xdbff)) {
            words.pop();
        }
        String::from_utf16(&words).ok()?
    } else {
        match std::str::from_utf8(bytes) {
            Ok(v) => v.trim_start_matches('\u{feff}').to_owned(),
            Err(e) if e.error_len().is_none() && truncated => {
                std::str::from_utf8(&bytes[..e.valid_up_to()])
                    .ok()?
                    .trim_start_matches('\u{feff}')
                    .to_owned()
            }
            Err(_)
                if matches!(ext, "csv" | "tsv" | "txt") && !bytes.starts_with(b"\xef\xbb\xbf") =>
            {
                legacy_chinese(bytes, truncated)?
            }
            Err(_) => return None,
        }
    };
    if text.contains('\0') {
        return None;
    }
    Some((text.replace("\r\n", "\n").replace('\r', "\n"), truncated))
}
fn pdf(bytes: &[u8], index: u32) -> Option<Content> {
    let input = unsafe { SHCreateMemStream(Some(bytes))? };
    let data: IRandomAccessStream =
        unsafe { CreateRandomAccessStreamOverStream(&input, BSOS_DEFAULT).ok()? };
    let loader = factory::<PdfDocument, IPdfDocumentStatics>().ok()?;
    // Same LoadFromStreamAsync ABI as PdfDocument, with an apartment-local
    // factory. The returned COM reference is transferred to the operation.
    let load: IAsyncOperation<PdfDocument> = unsafe {
        let mut value = std::ptr::null_mut();
        (loader.vtable().LoadFromStreamAsync)(loader.as_raw(), data.as_raw(), &mut value)
            .ok()
            .ok()?;
        if value.is_null() {
            return None;
        }
        IAsyncOperation::from_raw(value)
    };
    let doc = load.get().ok()?;
    let pages = doc.PageCount().ok()?;
    if index >= pages {
        return None;
    }
    let pg = doc.GetPage(index).ok()?;
    let size = pg.Size().ok()?;
    let length = size.Width.max(size.Height);
    if !length.is_finite() || length <= 0. || size.Width <= 0. || size.Height <= 0. {
        return None;
    }
    let scale = (1800. / length).min(4.);
    let options = activate::<PdfPageRenderOptions>()?;
    options
        .SetDestinationWidth((size.Width * scale).round().max(1.) as u32)
        .ok()?;
    options
        .SetDestinationHeight((size.Height * scale).round().max(1.) as u32)
        .ok()?;
    let output = unsafe { SHCreateMemStream(None)? };
    let stream: IRandomAccessStream =
        unsafe { CreateRandomAccessStreamOverStream(&output, BSOS_DEFAULT).ok()? };
    pg.RenderWithOptionsToStreamAsync(&stream, &options)
        .ok()?
        .get()
        .ok()?;
    let _ = pg.Close();
    let count = stream.Size().ok()?;
    if count == 0 || count > 18 << 20 {
        return None;
    }
    let mut bytes = vec![0; count as usize];
    unsafe {
        output.Seek(0, STREAM_SEEK_SET, None).ok()?;
        let mut used = 0;
        output
            .Read(bytes.as_mut_ptr().cast(), count as u32, Some(&mut used))
            .ok()
            .ok()?;
        if used as u64 != count {
            return None;
        }
    }
    Some(Content::Pdf {
        image: super::super::link::gallery::decode_file(&bytes, 1850)?,
        page: index,
        pages,
    })
}

#[test]
fn pdf_preview_decodes_a_bounded_page_and_rejects_an_invalid_index() {
    use lopdf::{dictionary, Document};
    let mut d = Document::with_version("1.5");
    let tree = d.new_object_id();
    let content = d.add_object(lopdf::Stream::new(
        dictionary! {},
        b"q 0 0 1 rg 1 1 40 30 re f Q".to_vec(),
    ));
    let page = d.add_object(
        dictionary! {"Type"=>"Page","Parent"=>tree,"Contents"=>content,"Resources"=>dictionary!{}},
    );
    d.set_object(tree,dictionary!{"Type"=>"Pages","Kids"=>vec![page.into()],"Count"=>1,"MediaBox"=>vec![0.into(),0.into(),300.into(),140.into()]});
    let catalog = d.add_object(dictionary! {"Type"=>"Catalog","Pages"=>tree});
    d.trailer.set("Root", catalog);
    let mut bytes = Vec::new();
    d.save_to(&mut bytes).unwrap();
    let Content::Pdf {
        image,
        page: 0,
        pages: 1,
    } = inspect("通知.pdf", &bytes, 0).unwrap()
    else {
        panic!("pdf page")
    };
    assert!(image.0 > image.1 && image.0 <= 1800);
    assert!(inspect("通知.pdf", &bytes, 1).is_err());
}
#[test]
fn chinese_office_exports_and_clipped_characters_stay_readable() {
    let bytes = [
        186, 207, 205, 172, 44, 184, 186, 212, 240, 200, 203, 10, 209, 211, 198, 218, 44, 214, 220,
        195, 247,
    ];
    let Content::Text {
        table: Some(rows), ..
    } = inspect("项目.CSV", &bytes, 0).unwrap()
    else {
        panic!()
    };
    assert_eq!(rows[1][1], "周明");
    assert_eq!(
        decode_text(&bytes, 20, "csv"),
        Some(("合同,负责人\n延期,周".into(), true))
    );
    assert!(decode_text(&bytes, 64, "json").is_none());
    assert!(decode_text(b"\xef\xbb\xbf\xba\xcf", 64, "txt").is_none());
    assert!(decode_text(b"\xff\xfe\x00\xd8", 64, "txt").is_none());
    assert_eq!(
        decode_text(b"\xfe\xff\x4e\x2d\xd8\x3d\xdc\xc4", 6, "txt"),
        Some(("中".into(), true))
    );
    let clipped = format!("name,total\n合同,{}", "2".repeat(70 << 10));
    assert!(matches!(
        inspect("费用.csv", clipped.as_bytes(), 0),
        Ok(Content::Text {
            table: None,
            excerpt: true,
            ..
        })
    ));
}
#[test]
fn quoted_tables_preserve_empty_cells_and_embedded_delimiters() {
    let data = records("项目,\"一,二\",,\"说\"\"好\"\n明天,\"分\n行\",3,4", "csv").unwrap();
    assert_eq!(data[0], ["项目", "一,二", "", "说\"好"]);
    assert_eq!(data[1], ["明天", "分\n行", "3", "4"]);
    assert_eq!(
        records("sep=;\r\n品名;件数\r\n样品;12", "csv").unwrap()[1],
        ["样品", "12"]
    );
    assert_eq!(records("\"标题\"\t日期", "xlsx").unwrap()[0][0], "\"标题\"");
    for value in [
        "a,b\n\"unfinished",
        "a,\"a\"b",
        "1,2,\n\"",
        "no separators",
        &"a,".repeat(20),
        &"1,2\n".repeat(201),
        &"1,2,3,4,5,6,7,8,9,10,11,12,13\n".repeat(190),
        &format!("a,{}", "🦀".repeat(8192)),
    ] {
        assert!(records(value, "csv").is_none());
    }
    for raw in ["a,\"b\nc\",d", "a,\"b\nc", ""] {
        let Content::Text { value, .. } = inspect("text.csv", raw.as_bytes(), 0).unwrap() else {
            panic!()
        };
        assert_eq!(value.as_ref(), raw);
    }
    assert!(records("a,b,c", "txt").is_none());
    assert_eq!(
        decode_text(b"\xff\xfe\x2d\x4e", 1024, "txt").unwrap().0,
        "中"
    );
    assert!(decode_text(b"doc\x00\x01", 1024, "txt").is_none());
}
