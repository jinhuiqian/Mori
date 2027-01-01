//! Read a bounded, visible excerpt directly from an Office package. Never
//! extract members, start an Office app or follow an external relationship.
use std::collections::HashMap;
use windows::{
    core::{Interface, HSTRING, PCWSTR},
    Data::Xml::Dom::{IXmlNode, XmlDocument, XmlLoadSettings},
    Win32::{
        Storage::Packaging::Opc::*,
        System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER},
        UI::Shell::SHCreateMemStream,
    },
};
const PART_LIMIT: usize = 3 << 20;
const OUTPUT: usize = 12 * 1024;
const COLS: usize = 20;

struct Package {
    factory: IOpcFactory,
    parts: IOpcPartSet,
    remaining: usize,
}
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}
fn xml(data: &[u8]) -> Option<IXmlNode> {
    let text = std::str::from_utf8(data)
        .ok()?
        .trim_start_matches('\u{feff}');
    if text.contains('\0') {
        return None;
    }
    let doc = super::render::activate::<XmlDocument>()?;
    let limits = super::render::activate::<XmlLoadSettings>()?;
    limits.SetProhibitDtd(true).ok()?;
    limits.SetResolveExternals(false).ok()?;
    limits.SetMaxElementDepth(96).ok()?;
    doc.LoadXmlWithSettings(&HSTRING::from(text), &limits)
        .ok()?;
    doc.DocumentElement().ok()?.cast().ok()
}
fn nodes(n: &IXmlNode, path: &str, max: u32) -> Vec<IXmlNode> {
    let Ok(list) = n.SelectNodes(&HSTRING::from(path)) else {
        return vec![];
    };
    (0..list.Length().unwrap_or_default().min(max))
        .filter_map(|i| list.GetAt(i).ok())
        .collect()
}
fn attr(n: &IXmlNode, k: &str) -> String {
    n.Attributes()
        .and_then(|x| x.GetNamedItem(&HSTRING::from(k)))
        .and_then(|v| v.InnerText())
        .map(|v| v.to_string_lossy())
        .unwrap_or_default()
}
fn content(n: &IXmlNode) -> String {
    n.InnerText()
        .map(|v| v.to_string_lossy())
        .unwrap_or_default()
}
fn on(s: &str) -> bool {
    matches!(s, "1" | "true" | "on")
}
fn off(s: &str) -> bool {
    matches!(s, "0" | "false" | "off")
}
fn rich(node: &IXmlNode) -> String {
    nodes(
        node,
        "./*[local-name()='t'] | ./*[local-name()='r']/*[local-name()='t']",
        1024,
    )
    .iter()
    .map(content)
    .collect()
}
fn add_line(out: &mut String, s: &str) -> bool {
    if s.trim().is_empty() {
        return false;
    }
    if !out.is_empty() {
        out.push('\n')
    }
    let mut used = out.encode_utf16().count();
    for ch in s.chars() {
        used += ch.len_utf16();
        if used > OUTPUT {
            return true;
        }
        out.push(ch)
    }
    used == OUTPUT
}

impl Package {
    fn open(data: &[u8]) -> Option<Self> {
        if !(22..=32 << 20).contains(&data.len()) || !data.starts_with(b"PK\x03\x04") {
            return None;
        }
        unsafe {
            let factory: IOpcFactory =
                CoCreateInstance(&OpcFactory, None, CLSCTX_INPROC_SERVER).ok()?;
            let stream = SHCreateMemStream(Some(data))?;
            let package = factory
                .ReadPackageFromStream(&stream, OPC_READ_DEFAULT)
                .ok()?;
            let parts = package.GetPartSet().ok()?;
            let iter = parts.GetEnumerator().ok()?;
            let mut n = 0;
            while iter.MoveNext().ok()?.as_bool() {
                n += 1;
                if n > 4096 {
                    return None;
                }
            }
            Some(Self {
                factory,
                parts,
                remaining: 8 << 20,
            })
        }
    }
    fn part(&self, path: &str) -> Option<IOpcPart> {
        unsafe {
            let path = wide(path);
            let uri = self.factory.CreatePartUri(PCWSTR(path.as_ptr())).ok()?;
            self.parts.GetPart(&uri).ok()
        }
    }
    fn document(&mut self, part: &IOpcPart) -> Option<IXmlNode> {
        let stream = unsafe { part.GetContentStream().ok()? };
        let mut buf = [0u8; 16384];
        let mut bytes = Vec::new();
        loop {
            let mut n = 0;
            unsafe {
                stream
                    .Read(buf.as_mut_ptr().cast(), buf.len() as u32, Some(&mut n))
                    .ok()
                    .ok()?
            }
            if n == 0 {
                break;
            }
            self.remaining = self.remaining.checked_sub(n as usize)?;
            if bytes.len() + n as usize > PART_LIMIT {
                return None;
            }
            bytes.extend_from_slice(buf.get(..n as usize)?);
        }
        xml(&bytes)
    }
    fn child(&self, parent: &IOpcPart, entry: &IXmlNode, kind: &str) -> Option<IOpcPart> {
        let key = nodes(
            entry,
            "@*[local-name()='id' and contains(namespace-uri(),'/relationships')]",
            1,
        )
        .first()
        .map(content)?;
        if key.is_empty() || key.len() > 160 {
            return None;
        }
        let id = wide(&key);
        unsafe {
            let link = parent
                .GetRelationshipSet()
                .ok()?
                .GetRelationship(PCWSTR(id.as_ptr()))
                .ok()?;
            if link.GetTargetMode().ok()? != OPC_URI_TARGET_MODE_INTERNAL {
                return None;
            }
            let rel = link.GetRelationshipType().ok()?;
            let name = rel.to_string();
            CoTaskMemFree(Some(rel.as_ptr().cast()));
            if name.ok()?.rsplit('/').next() != Some(kind) {
                return None;
            }
            let target = link.GetTargetUri().ok()?;
            let uri = parent.GetName().ok()?.CombinePartUri(&target).ok()?;
            let path = uri.GetPath().ok()?.to_string();
            let prefix = if kind == "worksheet" {
                "/xl/worksheets/"
            } else {
                "/ppt/slides/"
            };
            let file = path.strip_prefix(prefix)?.strip_suffix(".xml")?;
            if file.is_empty()
                || file.len() > 144
                || !file
                    .bytes()
                    .all(|x| x.is_ascii_alphanumeric() || x == b'_' || x == b'-')
            {
                return None;
            }
            self.parts.GetPart(&uri).ok()
        }
    }
    fn word(&mut self) -> Option<String> {
        let doc = self.document(&self.part("/word/document.xml")?)?;
        let mut out = String::new();
        for para in nodes(&doc,"./*[local-name()='body']//*[local-name()='p' and not(ancestor::*[local-name()='del' or local-name()='moveFrom' or local-name()='txbxContent' or local-name()='p'])]",240){
            let mut line=String::new();
            for run in nodes(&para,".//*[local-name()='r' and not(ancestor::*[local-name()='del' or local-name()='moveFrom' or local-name()='txbxContent'])]",2048){
                if nodes(&run,"./*[local-name()='rPr']/*[local-name()='vanish' or local-name()='webHidden']",8).iter().any(|n|!off(&attr(n,"w:val"))){continue}
                for node in nodes(&run,"./*[local-name()='t' or local-name()='tab' or local-name()='br' or local-name()='cr']",2048){
                    let name=node.NodeName().ok()?.to_string_lossy();
                    match name.rsplit(':').next()?{"t"=>line.push_str(&content(&node)),"tab"=>line.push('\t'),_=>line.push('\n')}
                }
            }
            if add_line(&mut out,line.trim()){break}
        }
        (!out.is_empty()).then_some(out)
    }
    fn slides(&mut self) -> Option<String> {
        let part = self.part("/ppt/presentation.xml")?;
        let book = self.document(&part)?;
        let mut out = String::new();
        for entry in nodes(
            &book,
            "./*[local-name()='sldIdLst']/*[local-name()='sldId']",
            10,
        ) {
            let Some(page) = self.child(&part, &entry, "slide") else {
                continue;
            };
            let page = self.document(&page)?;
            if off(&attr(&page, "show")) {
                continue;
            }
            let mut text = String::new();
            for shape in nodes(
                &page,
                "./*[local-name()='cSld']/*[local-name()='spTree']//*[local-name()='sp']",
                100,
            ) {
                if nodes(&shape,"ancestor-or-self::*/*[local-name()='nvSpPr' or local-name()='nvGrpSpPr']/*[local-name()='cNvPr']",128).iter().any(|n|on(&attr(n,"hidden"))){continue}
                for para in nodes(
                    &shape,
                    "./*[local-name()='txBody']/*[local-name()='p']",
                    300,
                ) {
                    let line: String = nodes(&para, ".//*[local-name()='t']", 1024)
                        .iter()
                        .map(content)
                        .collect();
                    if add_line(&mut text, line.trim()) {
                        break;
                    }
                }
            }
            if add_line(&mut out, &text) {
                break;
            }
        }
        (!out.is_empty()).then_some(out)
    }
    fn table(&mut self) -> Option<String> {
        let main = self.part("/xl/workbook.xml")?;
        let book = self.document(&main)?;
        let epoch = nodes(&book, "./*[local-name()='workbookPr']", 1)
            .first()
            .is_some_and(|node| on(&attr(node, "date1904")));
        let part = nodes(
            &book,
            "./*[local-name()='sheets']/*[local-name()='sheet']",
            256,
        )
        .iter()
        .filter(|n| matches!(attr(n, "state").as_str(), "" | "visible"))
        .find_map(|s| self.child(&main, s, "worksheet"))?;
        let sheet = self.document(&part)?;
        let shared = if let Some(part) = self.part("/xl/sharedStrings.xml") {
            let strings = self.document(&part)?;
            nodes(&strings, "./*[local-name()='si']", 20000)
        } else {
            vec![]
        };
        let mut formats = Vec::new();
        let mut custom = HashMap::new();
        if let Some(part) = self.part("/xl/styles.xml") {
            let styles = self.document(&part)?;
            for xf in nodes(
                &styles,
                "./*[local-name()='cellXfs']/*[local-name()='xf']",
                4096,
            ) {
                formats.push(attr(&xf, "numFmtId").parse::<usize>().unwrap_or_default())
            }
            for fmt in nodes(
                &styles,
                "./*[local-name()='numFmts']/*[local-name()='numFmt']",
                4096,
            ) {
                if let Ok(id) = attr(&fmt, "numFmtId").parse::<usize>() {
                    custom.insert(id, attr(&fmt, "formatCode").to_lowercase());
                }
            }
        }
        let mut hidden = [false; COLS];
        for col in nodes(
            &sheet,
            "./*[local-name()='cols']/*[local-name()='col']",
            4096,
        ) {
            if !on(&attr(&col, "hidden")) && attr(&col, "width").parse::<f32>().ok() != Some(0.) {
                continue;
            }
            let min = attr(&col, "min").parse::<usize>().ok()?.saturating_sub(1);
            let end = attr(&col, "max").parse::<usize>().ok()?.min(COLS);
            if min < end {
                hidden[min..end].fill(true)
            }
        }
        let mut out = String::new();
        let mut filled = 0;
        let mut strings = HashMap::new();
        for row in nodes(
            &sheet,
            "./*[local-name()='sheetData']/*[local-name()='row']",
            2048,
        ) {
            if on(&attr(&row, "hidden")) || attr(&row, "ht").parse::<f32>().ok() == Some(0.) {
                continue;
            }
            let mut cells = vec![String::new(); COLS];
            let mut next = 0;
            for cell in nodes(&row, "./*[local-name()='c']", COLS as u32) {
                let index = column(&attr(&cell, "r")).unwrap_or(next);
                next = index.saturating_add(1);
                if index >= COLS || hidden[index] {
                    continue;
                }
                let style = attr(&cell, "s").parse::<usize>().unwrap_or_default();
                let format = *formats.get(style).unwrap_or(&0);
                let pattern = custom.get(&format).map_or("", String::as_str);
                if pattern == ";;;" {
                    continue;
                }
                let raw = nodes(&cell, "./*[local-name()='v']", 1)
                    .first()
                    .map(content)
                    .unwrap_or_default();
                let value = match attr(&cell, "t").as_str() {
                    "s" => {
                        let Ok(n) = raw.parse::<usize>() else {
                            continue;
                        };
                        let Some(node) = shared.get(n) else { continue };
                        strings.entry(n).or_insert_with(|| rich(node)).clone()
                    }
                    "inlineStr" => nodes(&cell, "./*[local-name()='is']", 1)
                        .first()
                        .map(rich)
                        .unwrap_or_default(),
                    "b" => {
                        if on(&raw) {
                            "TRUE".into()
                        } else {
                            "FALSE".into()
                        }
                    }
                    "" | "n" => number(&raw, format, pattern, epoch),
                    _ => raw,
                };
                cells[index] = value.trim().replace(['\t', '\n', '\r'], " ");
            }
            let line = cells
                .into_iter()
                .enumerate()
                .filter_map(|(i, s)| (!hidden[i]).then_some(s))
                .collect::<Vec<_>>()
                .join("\t");
            if add_line(&mut out, line.trim_end_matches('\t')) {
                break;
            }
            filled += 1;
            if filled >= 80 {
                break;
            }
        }
        (!out.is_empty()).then_some(out)
    }
}
fn column(reference: &str) -> Option<usize> {
    let mut n = 0usize;
    for ch in reference.bytes().take_while(u8::is_ascii_alphabetic) {
        n = n
            .saturating_mul(26)
            .saturating_add((ch.to_ascii_uppercase() - b'A' + 1) as usize);
    }
    n.checked_sub(1)
}
fn number(raw: &str, format: usize, pattern: &str, epoch: bool) -> String {
    let Some(value) = raw.parse::<f64>().ok().filter(|v| v.is_finite()) else {
        return raw.into();
    };
    if matches!(format, 9 | 10) || pattern.ends_with('%') {
        let pct = format!("{:.8}", value * 100.);
        return format!("{}%", pct.trim_end_matches('0').trim_end_matches('.'));
    }
    if (matches!(format, 14..=17 | 22) || pattern.contains('y') && pattern.contains('d'))
        && (0.0..2957000.).contains(&value)
    {
        if value == 60. && !epoch {
            return "1900-02-29".into();
        }
        // Excel's epoch includes a fictitious leap day in 1900.
        let offset = if epoch {
            1462.
        } else if value < 60. {
            1.
        } else {
            0.
        };
        let ticks = ((value + offset - 25569.) * 86400.).round() as i64 + 11644473600;
        let ticks = (ticks as u64) * 10_000_000;
        use windows_sys::Win32::{Foundation::FILETIME, System::Time::FileTimeToSystemTime};
        let ft = FILETIME {
            dwLowDateTime: ticks as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        };
        let mut st = unsafe { std::mem::zeroed() };
        if unsafe { FileTimeToSystemTime(&ft, &mut st) } != 0 {
            let mut s = format!("{:04}-{:02}-{:02}", st.wYear, st.wMonth, st.wDay);
            if format == 22 || pattern.contains('h') {
                s.push_str(&format!(" {:02}:{:02}", st.wHour, st.wMinute))
            }
            return s;
        }
    }
    raw.into()
}
pub(super) fn excerpt(data: &[u8], ext: &str) -> Option<String> {
    let mut doc = Package::open(data)?;
    match ext {
        "xlsx" => doc.table(),
        "pptx" => doc.slides(),
        "docx" => doc.word(),
        _ => None,
    }
}
#[cfg(test)]
pub(in super::super) fn worksheet_fixture() -> Vec<u8> {
    fixture("xlsx")
}
#[cfg(test)]
fn fixture(kind: &str) -> Vec<u8> {
    use windows::core::w;
    use windows::Win32::System::Com::{STREAM_SEEK_END, STREAM_SEEK_SET};
    unsafe {
        let _com = super::super::link::gallery::Apartment::new();
        let factory: IOpcFactory =
            CoCreateInstance(&OpcFactory, None, CLSCTX_INPROC_SERVER).unwrap();
        let package = factory.CreatePackage().unwrap();
        let parts = package.GetPartSet().unwrap();
        let put = |name: &str, data: &str| {
            let uri = factory.CreatePartUri(PCWSTR(wide(name).as_ptr())).unwrap();
            let part = parts
                .CreatePart(&uri, w!("application/xml"), OPC_COMPRESSION_NORMAL)
                .unwrap();
            part.GetContentStream()
                .unwrap()
                .Write(data.as_ptr().cast(), data.len() as u32, None)
                .ok()
                .unwrap();
            part
        };
        match kind {
            "docx" => {
                put(
                    "/word/document.xml",
                    r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
                <w:p><w:r><w:t>项目进度</w:t><w:tab/><w:t>完成</w:t></w:r>
                <w:r><w:rPr><w:vanish/></w:rPr><w:t>HiddenRun</w:t></w:r>
                <w:del><w:r><w:t>Old</w:t></w:r></w:del></w:p>
                <w:p><w:r><w:t>会议纪要</w:t></w:r></w:p></w:body></w:document>"#,
                );
            }
            "pptx" => {
                let book = put(
                    "/ppt/presentation.xml",
                    r#"<presentation xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sldIdLst><sldId r:id="p1"/></sldIdLst></presentation>"#,
                );
                let slide = put(
                    "/ppt/slides/slide2.xml",
                    r#"<sld><cSld><spTree>
                <sp><txBody><p><r><t>第一章</t></r></p></txBody></sp>
                <sp><nvSpPr><cNvPr hidden="true"/></nvSpPr><txBody><p><r><t>Private</t></r></p></txBody></sp>
                </spTree></cSld></sld>"#,
                );
                let target = book
                    .GetName()
                    .unwrap()
                    .GetRelativeUri(&slide.GetName().unwrap())
                    .unwrap();
                book.GetRelationshipSet().unwrap().CreateRelationship(w!("p1"),w!("http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide"),&target,OPC_URI_TARGET_MODE_INTERNAL).unwrap();
            }
            _ => {
                let book = put(
                    "/xl/workbook.xml",
                    r#"<workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet state="hidden" r:id="rId1"/><sheet r:id="rId2"/></sheets></workbook>"#,
                );
                let a = put(
            "/xl/worksheets/sheet1.xml",
            "<worksheet><sheetData><row><c><v>HiddenSheet</v></c></row></sheetData></worksheet>",
        );
                let b = put(
                    "/xl/worksheets/sheet2.xml",
                    r#"<worksheet><cols><col min="3" max="3" hidden="1"/></cols><sheetData>
            <row><c t="s"><v>0</v></c><c t="inlineStr"><is><t>交付进度</t></is></c><c><v>HiddenColumn</v></c><c r="D1" t="inlineStr"><is><t>计划交付日</t></is></c><c t="inlineStr"><is><t>负责人</t></is></c></row>
            <row hidden="true"><c><v>HiddenRow</v></c></row>
            <row><c t="s"><v>1</v></c><c s="1"><v>0.625</v></c><c r="D3" s="2"><v>45292</v></c><c r="E3" t="inlineStr"><is><t>方宇</t></is></c></row>
            <row><c t="s"><v>2</v></c><c s="1"><v>0.5</v></c><c r="D4" s="2"><v>45293</v></c><c r="E4" t="inlineStr"><is><t>何佳</t></is></c></row>
            <row><c t="s"><v>3</v></c><c s="1"><v>1</v></c><c r="D5" s="2"><v>45294</v></c><c r="E5" t="inlineStr"><is><t>林工</t></is></c></row>
            </sheetData></worksheet>"#,
                );
                put("/xl/sharedStrings.xml","<sst><si><t>项目名称</t></si><si><t>海桥客户合同</t></si><si><t>新港补充协议</t></si><si><t>商旅报销明细</t></si></sst>");
                put(
                    "/xl/styles.xml",
                    r#"<styleSheet><cellXfs><xf numFmtId="0"/><xf numFmtId="9"/><xf numFmtId="14"/></cellXfs></styleSheet>"#,
                );
                let links = book.GetRelationshipSet().unwrap();
                for (id, part) in [(w!("rId1"), a), (w!("rId2"), b)] {
                    let rel = book
                        .GetName()
                        .unwrap()
                        .GetRelativeUri(&part.GetName().unwrap())
                        .unwrap();
                    links.CreateRelationship(id,w!("http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet"),&rel,OPC_URI_TARGET_MODE_INTERNAL).unwrap();
                }
            }
        }
        let stream = SHCreateMemStream(None).unwrap();
        factory
            .WritePackageToStream(&package, OPC_WRITE_DEFAULT, &stream)
            .unwrap();
        let mut len = 0u64;
        stream.Seek(0, STREAM_SEEK_END, Some(&mut len)).unwrap();
        stream.Seek(0, STREAM_SEEK_SET, None).unwrap();
        let mut result = vec![0; len as usize];
        stream
            .Read(result.as_mut_ptr().cast(), len as u32, None)
            .ok()
            .unwrap();
        result
    }
}
#[test]
fn office_ignores_hidden_revisions_and_hidden_shapes() {
    let _com = super::super::link::gallery::Apartment::new();
    assert_eq!(excerpt(&fixture("pptx"), "pptx").as_deref(), Some("第一章"));
    assert_eq!(
        excerpt(&fixture("docx"), "docx").as_deref(),
        Some("项目进度\t完成\n会议纪要")
    );
}
#[test]
fn sheet_uses_visible_relationship_order_and_saved_formats() {
    let bytes = worksheet_fixture();
    let _com = super::super::link::gallery::Apartment::new();
    let text = excerpt(&bytes, "xlsx").expect("workbook excerpt");
    assert!(
        text.contains("海桥客户合同\t62.5%\t2024-01-01\t方宇"),
        "{text}"
    );
    assert!(!text.contains("Hidden"));
    assert_eq!(number("60", 14, "", false), "1900-02-29");
    assert!(xml(b"<!DOCTYPE node [<!ENTITY label 'ignored'>]><node>&label;</node>").is_none());
}
