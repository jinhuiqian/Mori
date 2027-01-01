//! Copy only the objects reachable from selected pages. Give each source
//! its own reference map, so identically numbered fonts/images cannot collide.
use super::*;
use lopdf::{dictionary, Dictionary, Document, Object, ObjectId};
use std::collections::HashMap;
const PDF: &str = "无法读取 PDF，请检查文件是否加密或损坏。";
use crate::shelf::page_range::{pages, LIMIT};
fn flatten_page(doc: &Document, id: ObjectId) -> Result<Dictionary> {
    let mut page = doc.get_dictionary(id).map_err(|_| PDF)?.clone();
    let mut parent = page.remove(b"Parent");
    let mut seen = HashSet::new();
    while let Some(v) = parent {
        let id = v.as_reference().map_err(|_| PDF)?;
        if !seen.insert(id) || seen.len() > 128 {
            return Err(PDF);
        }
        let node = doc.get_dictionary(id).map_err(|_| PDF)?;
        for key in ["Resources", "MediaBox", "CropBox", "Rotate"] {
            if !page.has(key.as_bytes()) {
                if let Ok(v) = node.get(key.as_bytes()) {
                    page.set(key, v.clone())
                }
            }
        }
        parent = node.get(b"Parent").ok().cloned();
    }
    if !page.has(b"MediaBox") {
        return Err(PDF);
    }
    Ok(page)
}
struct Import<'a> {
    doc: &'a Document,
    out: &'a mut Document,
    map: HashMap<ObjectId, ObjectId>,
    pending: Vec<(ObjectId, ObjectId)>,
}
impl Import<'_> {
    fn remap(&mut self, obj: &mut Object, depth: u32) -> Result<()> {
        if depth > 128 {
            return Err(PDF);
        }
        match obj {
            Object::Reference(old) => {
                if let Some(new) = self.map.get(old) {
                    *old = *new;
                    return Ok(());
                }
                let Some(value) = self.doc.objects.get(old) else {
                    *obj = Object::Null;
                    return Ok(());
                };
                // An annotation may refer to a page outside this extraction.
                // Following its page tree would also export the excluded pages.
                if value.as_dict().is_ok_and(|d| {
                    d.has_type(b"Pages") || d.has_type(b"Page") || d.has_type(b"Catalog")
                }) {
                    *obj = Object::Null;
                    return Ok(());
                }
                let new = self.out.new_object_id();
                self.pending.push((*old, new));
                self.map.insert(*old, new);
                *old = new;
            }
            Object::Array(a) => {
                for v in a {
                    self.remap(v, depth + 1)?
                }
            }
            Object::Dictionary(d) => {
                for (_, v) in d.iter_mut() {
                    self.remap(v, depth + 1)?
                }
            }
            Object::Stream(s) => {
                for (_, v) in s.dict.iter_mut() {
                    self.remap(v, depth + 1)?
                }
            }
            _ => {}
        }
        Ok(())
    }
}
struct Book {
    doc: Document,
    root: ObjectId,
    kids: Vec<Object>,
}
impl Book {
    fn new() -> Self {
        let mut doc = Document::with_version("1.7");
        let root = doc.new_object_id();
        Self {
            doc,
            root,
            kids: vec![],
        }
    }
    fn append(&mut self, job: &Call, src: &Document, ids: &[ObjectId]) -> Result<()> {
        if ids.is_empty() {
            return Err(PDF);
        }
        if self.kids.len() + ids.len() > 1000 {
            return Err(LIMIT);
        }
        let mut import = Import {
            doc: src,
            out: &mut self.doc,
            map: HashMap::new(),
            pending: vec![],
        };
        for &id in ids {
            let new = import.out.new_object_id();
            if import.map.insert(id, new).is_some() {
                return Err(PDF);
            }
            self.kids.push(new.into())
        }
        for &id in ids {
            job.check_job()?;
            let mut page = Object::Dictionary(flatten_page(src, id)?);
            import.remap(&mut page, 0)?;
            page.as_dict_mut()
                .map_err(|_| PDF)?
                .set("Parent", self.root);
            import.out.set_object(import.map[&id], page);
        }
        while let Some((old, new)) = import.pending.pop() {
            job.check_job()?;
            let mut object = src.objects.get(&old).ok_or(PDF)?.clone();
            import.remap(&mut object, 0)?;
            import.out.set_object(new, object)
        }
        Ok(())
    }
    fn save(mut self, job: &Call, root: &Path, name: &str, out: &mut Output) -> Result<()> {
        self.doc.set_object(
            self.root,
            dictionary! {"Type"=>"Pages","Count"=>self.kids.len()as i64,"Kids"=>self.kids},
        );
        let catalog = self
            .doc
            .add_object(dictionary! {"Type"=>"Catalog","Pages"=>self.root});
        self.doc.trailer.set("Root", catalog);
        out.write_file(root, name, "pdf", 256 << 20, |f| {
            job.check_job()?;
            let mut writer = io::BufWriter::new(&mut *f);
            self.doc.save_to(&mut writer).map_err(|_| WRITE)?;
            writer.flush().map_err(|_| WRITE)?;
            drop(writer);
            file_sha(f, &job.active)
        })
    }
}
pub(super) fn process(job: &Call, root: &Path, files: &[Input], out: &mut Output) -> Result<()> {
    let tool = text(&job.args, "tool");
    if files.is_empty()
        || files.iter().any(|f| !f.ext().eq_ignore_ascii_case("pdf"))
        || if tool == "merge" {
            files.len() < 2
        } else {
            files.len() != 1
        }
    {
        return Err("请选择要处理的 PDF。");
    }
    let mut remaining = 256 << 20;
    let mut book = Book::new();
    for f in files {
        job.check_job()?;
        let bytes = f.read(remaining)?;
        remaining -= bytes.len();
        let src = Document::load_mem(&bytes).map_err(|_| PDF)?;
        drop(bytes);
        if src.is_encrypted() || src.encryption_state.is_some() {
            return Err(PDF);
        }
        let ids: Vec<_> = src.page_iter().collect();
        if ids.is_empty() {
            return Err("文档没有可用页面。");
        }
        match tool {
            "split" => {
                if ids.len() > 200 {
                    return Err("拆分最多生成 200 份文件，可先提取部分页面。");
                }
                for (i, id) in ids.iter().enumerate() {
                    let mut page = Book::new();
                    page.append(job, &src, &[*id])?;
                    page.save(job, root, &format!("{} 第{:03}页", f.stem(), i + 1), out)?;
                }
                return Ok(());
            }
            "extract" => {
                let chosen: Vec<_> = pages(text(&job.args, "pages"), ids.len())?
                    .iter()
                    .map(|&n| ids[n])
                    .collect();
                book.append(job, &src, &chosen)?;
            }
            _ => book.append(job, &src, &ids)?,
        }
    }
    let name = if tool == "extract" {
        format!("{} 提取", files[0].stem())
    } else {
        text(&job.args, "name").trim().to_owned()
    };
    book.save(job, root, &name, out)
}
#[test]
fn page_order_inherited_boxes_and_isolated_resources() {
    assert_eq!(pages("3，1–2", 3).unwrap(), [2, 0, 1]);
    assert_eq!(pages("３、１ 至 ２；５～６", 6).unwrap(), [2, 0, 1, 4, 5]);
    assert!(pages("１至３、２", 4).is_err());
    for bad in ["1,1", "0", "1-3,2", "3-1", "4", "2-3-4", ""] {
        assert!(pages(bad, 3).is_err())
    }
    let root = std::env::temp_dir().join(format!("mori-pdf-{}", draft::id().unwrap()));
    fs::create_dir(&root).unwrap();
    let mut job = Call::new("test".into(), 1, Arc::new(AtomicBool::new(true)), false);
    let mut out = Output::new();
    let mut files = vec![];
    for n in 0..2 {
        let mut d = Document::with_version("1.5");
        let tree = d.new_object_id();
        let content = d.add_object(lopdf::Stream::new(
            dictionary! {},
            format!("BT ({n}) Tj ET").into_bytes(),
        ));
        let page = d.add_object(dictionary! {"Type"=>"Page","Parent"=>tree,"Contents"=>content});
        d.set_object(tree,dictionary!{"Type"=>"Pages","Kids"=>vec![page.into()],"Count"=>1,"MediaBox"=>vec![0.into(),0.into(),(100+n).into(),200.into()],"Rotate"=>90});
        let catalog = d.add_object(dictionary! {"Type"=>"Catalog","Pages"=>tree});
        d.trailer.set("Root", catalog);
        let path = root.join(format!("{n}.pdf"));
        d.save(&path).unwrap();
        files.push(Input {
            path,
            sha: String::new(),
        });
    }
    let run = |job: &mut Call, out: &mut Output, inputs: &[Input], args: Value| {
        job.args = args;
        let at = out.rows.len();
        process(job, &root, inputs, out).unwrap();
        out.rows[at..]
            .iter()
            .map(|v| Input {
                path: PathBuf::from(text(v, "path")),
                sha: text(v, "sha").into(),
            })
            .collect::<Vec<_>>()
    };
    let both = run(
        &mut job,
        &mut out,
        &files,
        json!({"tool":"merge","name":"合并"}),
    );
    let reversed = run(
        &mut job,
        &mut out,
        &both,
        json!({"tool":"extract","pages":"2,1"}),
    );
    let split = run(&mut job, &mut out, &reversed, json!({"tool":"split"}));
    assert_eq!(split.len(), 2);
    for (i, f) in split.iter().enumerate() {
        let d = Document::load_mem(&f.read(MAX).unwrap()).unwrap();
        let id = d.page_iter().next().unwrap();
        assert_eq!(d.page_iter().count(), 1);
        assert_eq!(
            d.get_dictionary(id)
                .unwrap()
                .get(b"Rotate")
                .unwrap()
                .as_i64()
                .unwrap(),
            90
        );
        assert_eq!(
            d.get_page_content(id).unwrap(),
            format!("BT ({}) Tj ET", 1 - i).as_bytes()
        );
        assert_eq!(
            d.objects
                .values()
                .filter(|v| v.as_stream().is_ok_and(|s| !s.dict.has_type(b"XRef")))
                .count(),
            1
        );
    }
    drop(out);
    for input in files {
        fs::remove_file(input.path).unwrap()
    }
    fs::remove_dir(root).unwrap()
}
