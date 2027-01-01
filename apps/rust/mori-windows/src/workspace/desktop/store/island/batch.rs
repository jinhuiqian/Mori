//! Produce independent files on demand. The profile worker publishes the
//! rows only after rechecking the device, column revision and job token.
use super::*;
use shelf::{ids, index, read_shelf, valid};
use std::{io::Write, os::windows::fs::OpenOptionsExt, sync::Mutex};
mod images;
pub(super) mod incoming;
mod media;
mod pdf;
const INVALID_FILE: &str = "文件不可用或已改变，请重新选择。";
const LARGE: &str = "文件过大，请分批处理或缩小图片。";
const NAME: &str = "请使用有效的文件名。";
const IMAGE: &str = "无法处理这张图片。";
const MAX: usize = photos::MAX;
pub(crate) struct Output {
    pub(super) rows: Vec<Value>,
    pub(super) reply: Value,
    // Close write handles before the transaction rolls back on a stale reply.
    handles: Vec<File>,
    moved: Mutex<incoming::Moves>,
    files: Mutex<documents::Transaction>,
    directories: Mutex<incoming::Directories>,
    total: usize,
}
impl Output {
    fn new() -> Self {
        Self {
            rows: vec![],
            reply: json!({"names":[]}),
            handles: vec![],
            moved: Default::default(),
            files: Default::default(),
            directories: Default::default(),
            total: 0,
        }
    }
    pub(super) fn commit(&self) {
        self.moved
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .commit();
        self.files
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .commit();
        self.directories
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .commit();
    }
    fn add(&mut self, root: &Path, stem: &str, ext: &str, bytes: &[u8]) -> Result<()> {
        if bytes.len() > MAX {
            return Err(LARGE);
        }
        self.write_file(root, stem, ext, 256 << 20, |file| {
            file.write_all(bytes).map_err(|_| WRITE)?;
            digest(bytes)
        })
    }
    fn write_file(
        &mut self,
        root: &Path,
        stem: &str,
        ext: &str,
        limit: usize,
        write: impl FnOnce(&mut File) -> Result<String>,
    ) -> Result<()> {
        if !documents::leaf(stem) || reserved(stem) {
            return Err(NAME);
        }
        let id = draft::id().ok_or(WRITE)?;
        let mut name = String::new();
        for i in 0..1000 {
            name.clear();
            name.push_str(stem);
            if i > 0 {
                name.push_str(&format!(" ({i})"))
            }
            if !ext.is_empty() {
                name.push('.');
                name.push_str(ext)
            }
            if !documents::leaf(&name) {
                return Err(NAME);
            }
            let path = root.join(&name);
            let mut file = match fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .share_mode(1)
                .open(&path)
            {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(_) => return Err(WRITE),
                Ok(file) => file,
            };
            self.files
                .get_mut()
                .map_err(|_| WRITE)?
                .created
                .push(path.clone());
            let sha = write(&mut file)?;
            let size = file.metadata().map_err(|_| WRITE)?.len();
            self.total = self
                .total
                .checked_add(usize::try_from(size).map_err(|_| LARGE)?)
                .ok_or(LARGE)?;
            if size == 0 || self.total > limit {
                return Err(LARGE);
            }
            file.sync_data().map_err(|_| WRITE)?;
            self.handles.push(file);
            self.reply["names"]
                .as_array_mut()
                .unwrap()
                .push(json!(name));
            self.rows.push(json!({"id":id,"path":path,"addedAt":planner::now(),"managed":true,"contentType":"","originDir":"","sha":sha}));
            return Ok(());
        }
        Err(WRITE)
    }
}
use documents::reserved;
pub(super) fn file_sha(file: &mut File, active: &AtomicBool) -> Result<String> {
    use ring::digest::{Context, SHA256};
    use std::io::Seek;
    let mut state = Context::new(&SHA256);
    file.rewind().map_err(|_| WRITE)?;
    let mut buf = vec![0; 128 << 10];
    loop {
        if !active.load(Ordering::Acquire) {
            return Err(STALE);
        }
        let n = file.read(&mut buf).map_err(|_| INVALID_FILE)?;
        if n == 0 {
            break;
        }
        state.update(&buf[..n]);
    }
    Ok(state
        .finish()
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}
struct Input {
    path: PathBuf,
    sha: String,
}
impl Input {
    fn open_source(&self) -> Result<(File, fs::Metadata)> {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
            FILE_SHARE_READ,
        };
        if !valid(&self.path) || !documents::regular(&self.path) {
            return Err(INVALID_FILE);
        }
        let input = fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&self.path)
            .map_err(|_| INVALID_FILE)?;
        let meta = input.metadata().map_err(|_| INVALID_FILE)?;
        if !meta.is_file()
            || meta.file_attributes() & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_OFFLINE) != 0
        {
            return Err(INVALID_FILE);
        }
        if meta.len() > MAX as u64 {
            return Err(LARGE);
        }
        Ok((input, meta))
    }
    fn read_chunks(
        &self,
        job: &Call,
        input: &mut File,
        size: u64,
        buffer: &mut [u8],
        mut write: impl FnMut(&[u8]) -> Result<()>,
    ) -> Result<String> {
        use ring::digest::{Context, SHA256};
        let mut bytes = 0u64;
        let mut state = Context::new(&SHA256);
        loop {
            job.check_job()?;
            let n = input.read(buffer).map_err(|_| INVALID_FILE)?;
            if n == 0 {
                break;
            }
            bytes += n as u64;
            if bytes > size {
                return Err(INVALID_FILE);
            }
            state.update(&buffer[..n]);
            write(&buffer[..n])?;
        }
        if bytes != size {
            return Err(INVALID_FILE);
        }
        let sha = state
            .finish()
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        if !self.sha.is_empty() && self.sha != sha {
            return Err(INVALID_FILE);
        }
        Ok(sha)
    }
    fn read(&self, max: usize) -> Result<Vec<u8>> {
        if !valid(&self.path) || !documents::regular(&self.path) {
            return Err(INVALID_FILE);
        }
        if self.path.metadata().map_err(|_| INVALID_FILE)?.len() > max as u64 {
            return Err(LARGE);
        }
        let bytes = bounded(&self.path, max).map_err(|_| INVALID_FILE)?;
        if !self.sha.is_empty() && self.sha != digest(&bytes)? {
            return Err(INVALID_FILE);
        }
        Ok(bytes)
    }
    fn stem(&self) -> &str {
        self.path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Mori")
    }
    fn ext(&self) -> &str {
        self.path.extension().and_then(|s| s.to_str()).unwrap_or("")
    }
}
impl Call {
    fn check_job(&self) -> Result<()> {
        if self.live() {
            Ok(())
        } else {
            Err("处理已取消。")
        }
    }
    pub(in super::super) fn prepare_files(&self, profile: &Path) -> Result<Output> {
        self.check_job()?;
        let data = read_shelf(&profile.join("drop-shelf.json"))?;
        if digest(&serde_json::to_vec(&data).map_err(|_| STALE)?)? != self.stamp {
            return Err(STALE);
        }
        let args = &self.args;
        let cols = data["columns"].as_array().ok_or(STALE)?;
        let rows = cols[index(cols, text(args, "columnId"))?]["items"]
            .as_array()
            .ok_or(STALE)?;
        if self.method == "restoreItem" {
            return incoming::verify_moves(&profile.join("shelf-files"), rows, args, &self.active);
        }
        if self.method == "importItem" {
            let payload = self.drop_data.as_deref().ok_or(STALE)?;
            return incoming::prepare(self, profile, payload);
        }
        let list = ids(&args["itemIds"])?;
        if list.is_empty()
            || list.len() > 50
            || list.iter().collect::<HashSet<_>>().len() != list.len()
        {
            return Err(STALE);
        }
        let mut files = vec![];
        let root = profile.join("shelf-files");
        for id in list {
            let row = &rows[index(rows, id)?];
            let path = PathBuf::from(text(row, "path"));
            let sha = if row["managed"] == true {
                if path.parent() != Some(&root) || text(row, "sha").is_empty() {
                    return Err(STALE);
                }
                text(row, "sha").to_owned()
            } else {
                String::new()
            };
            files.push(Input { path, sha });
        }
        let tool = text(args, "tool");
        let name = text(args, "name").trim();
        // Reject an impossible name before opening or encoding the sources.
        if matches!(tool, "zip" | "imagePdf" | "text" | "merge" | "rename")
            && !documents::valid_shelf_name(name)
        {
            return Err(NAME);
        }
        let mut output = Output::new();
        if !matches!(tool, "inspect" | "phone") {
            documents::safe_dir(&root)?;
            if !valid(&root) {
                return Err(WRITE);
            }
        }
        match tool {
            "zip" => {
                output.write_file(&root, name, "zip", MAX, |out| archive(self, &files, out))?
            }
            "rename" => {
                let mut buffer = vec![0; 128 << 10];
                for (i, f) in files.iter().enumerate() {
                    self.check_job()?;
                    let stem = if files.len() > 1 {
                        format!("{name} {:02}", i + 1)
                    } else {
                        name.to_owned()
                    };
                    let (mut input, meta) = f.open_source()?;
                    output.write_file(&root, &stem, f.ext(), 256 << 20, |out| {
                        f.read_chunks(self, &mut input, meta.len(), &mut buffer, |part| {
                            out.write_all(part).map_err(|_| WRITE)
                        })
                    })?;
                }
            }
            "inspect" | "phone" | "text" | "qr"
                if files.len() == 1 && files[0].ext().eq_ignore_ascii_case("txt") =>
            {
                let bytes = files[0].read(1 << 20)?;
                let note = std::str::from_utf8(&bytes)
                    .map_err(|_| "请使用 UTF-8 文本。")?
                    .trim_start_matches('\u{feff}');
                if note.trim().is_empty() || note.contains('\0') {
                    return Err("没有可以处理的文字。");
                }
                if tool == "inspect" {
                    output.reply =
                        json!({"link":self.target.as_ref().is_some_and(|t|t.inspect(note))});
                } else if tool == "phone" {
                    let lost = "手机已切换或离线，请重新选择。";
                    if !self.recipient(args) {
                        return Err(lost);
                    }
                    self.target.as_ref().ok_or(lost)?.notify(
                        note,
                        self.active.clone(),
                        self.running.clone().ok_or(lost)?,
                    )?;
                    output.reply = json!({"message":"点手机通知打开网页"});
                } else if tool == "text" {
                    output.add(&root, name, "txt", note.as_bytes())?
                } else {
                    output.add(
                        &root,
                        &format!("{} 二维码", files[0].stem()),
                        "png",
                        &images::qr(note)?,
                    )?
                }
            }
            "compress" | "resize" | "png" | "jpg" | "stitch" | "imagePdf" => {
                images::process(self, &root, &files, &mut output)?
            }
            "merge" | "extract" | "split" => pdf::process(self, &root, &files, &mut output)?,
            "audio" | "gif" => media::process(self, &root, &files, &mut output)?,
            _ => return Err("此工具尚未接入。"),
        }
        self.check_job()?;
        Ok(output)
    }
}
// ZIP32 with UTF-8 basenames only. File payloads stream to the guarded
// destination. Only the short central directory and one read buffer stay live.
fn archive(job: &Call, files: &[Input], out: &mut File) -> Result<String> {
    use flate2::{write::DeflateEncoder, Compression, Crc};
    use std::io::{Seek, SeekFrom};
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::{
        Foundation::FILETIME, Storage::FileSystem::FileTimeToLocalFileTime,
        System::WindowsProgramming::FileTimeToDosDateTime,
    };
    let mut directory = Vec::new();
    let mut names = HashSet::new();
    let original = files
        .iter()
        .filter_map(|f| f.path.file_name()?.to_str().map(str::to_lowercase))
        .collect::<HashSet<_>>();
    let mut total = 0u64;
    let mut buf = vec![0; 128 << 10];
    for f in files {
        job.check_job()?;
        let mut name = f
            .path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or(NAME)?
            .to_owned();
        if !documents::valid_shelf_name(&name) {
            return Err(NAME);
        }
        if !names.insert(name.to_lowercase()) {
            let ext = f.ext();
            let separator = if ext.is_empty() { "" } else { "." };
            for k in 1..=files.len() {
                let candidate = format!("{} ({k}){separator}{ext}", f.stem());
                let key = candidate.to_lowercase();
                if !original.contains(&key) && names.insert(key) {
                    name = candidate;
                    break;
                }
            }
        }
        let (mut input, meta) = f.open_source()?;
        let len = meta.len();
        total += len;
        if total > 256 << 20 {
            return Err(LARGE);
        }
        let ticks = meta.last_write_time();
        let utc = FILETIME {
            dwLowDateTime: ticks as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        };
        let mut local = utc;
        let (mut day, mut time) = (33u16, 0u16);
        unsafe {
            if FileTimeToLocalFileTime(&utc, &mut local) == 0
                || FileTimeToDosDateTime(&local, &mut day, &mut time) == 0
            {
                (day, time) = (33, 0);
            }
        }
        let offset = out.stream_position().map_err(|_| WRITE)?;
        let mut header = Vec::with_capacity(26);
        for n in [20u16, 0x800, 8, time, day] {
            header.extend(n.to_le_bytes());
        }
        header.extend([0; 12]);
        header.extend((name.len() as u16).to_le_bytes());
        header.extend([0; 2]);
        out.write_all(b"PK\x03\x04")
            .and_then(|_| out.write_all(&header))
            .and_then(|_| out.write_all(name.as_bytes()))
            .map_err(|_| WRITE)?;
        let start = out.stream_position().map_err(|_| WRITE)?;
        let mut crc = Crc::new();
        let mut packed = DeflateEncoder::new(&mut *out, Compression::fast());
        f.read_chunks(job, &mut input, len, &mut buf, |part| {
            crc.update(part);
            packed.write_all(part).map_err(|_| WRITE)?;
            if packed.get_mut().stream_position().map_err(|_| WRITE)? > MAX as u64 {
                return Err(LARGE);
            }
            Ok(())
        })?;
        packed.finish().map_err(|_| WRITE)?;
        let end = out.stream_position().map_err(|_| WRITE)?;
        header[10..14].copy_from_slice(&crc.sum().to_le_bytes());
        header[14..18].copy_from_slice(&((end - start) as u32).to_le_bytes());
        header[18..22].copy_from_slice(&(len as u32).to_le_bytes());
        out.seek(SeekFrom::Start(offset + 14))
            .and_then(|_| out.write_all(&header[10..22]))
            .and_then(|_| out.seek(SeekFrom::Start(end)))
            .map_err(|_| WRITE)?;
        directory.extend_from_slice(b"PK\x01\x02\x14\x00");
        directory.extend_from_slice(&header);
        directory.extend([0; 10]);
        directory.extend((offset as u32).to_le_bytes());
        directory.extend_from_slice(name.as_bytes());
        if end + directory.len() as u64 + 22 > MAX as u64 {
            return Err(LARGE);
        }
    }
    let offset = out.stream_position().map_err(|_| WRITE)? as u32;
    let mut footer = b"PK\x05\x06\0\0\0\0".to_vec();
    for _ in 0..2 {
        footer.extend((files.len() as u16).to_le_bytes())
    }
    footer.extend((directory.len() as u32).to_le_bytes());
    footer.extend(offset.to_le_bytes());
    footer.extend([0; 2]);
    out.write_all(&directory)
        .and_then(|_| out.write_all(&footer))
        .map_err(|_| WRITE)?;
    job.check_job()?;
    file_sha(out, &job.active)
}
#[test]
fn zip_stream_and_retained_copy_avoid_collisions_and_discard_failed_writes() {
    let root = std::env::temp_dir().join(format!("mori-zip-stream-{}", draft::id().unwrap()));
    fs::create_dir_all(root.join("first")).unwrap();
    fs::create_dir_all(root.join("second")).unwrap();
    let a = root.join("first/资料.txt");
    let b = root.join("second/资料.txt");
    let c = root.join("second/资料 (1).txt");
    let existing = root.join("交付.zip");
    fs::write(&a, b"primary").unwrap();
    fs::write(&b, b"second").unwrap();
    fs::write(&c, vec![b'Z'; 512_003]).unwrap();
    fs::write(&existing, b"existing").unwrap();
    let mut job = Call::new("test".into(), 1, Arc::new(AtomicBool::new(true)), false);
    let mut entries = vec![
        Input {
            path: a.clone(),
            sha: digest(b"primary").unwrap(),
        },
        Input {
            path: b.clone(),
            sha: String::new(),
        },
        Input {
            path: c.clone(),
            sha: String::new(),
        },
    ];
    let mut output = Output::new();
    output
        .write_file(&root, "交付", "zip", MAX, |dest| {
            archive(&job, &entries, dest)
        })
        .unwrap();
    let target = root.join("交付 (1).zip");
    let zipped = fs::read(&target).unwrap();
    assert_eq!(output.rows[0]["sha"], digest(&zipped).unwrap());
    assert_eq!(output.reply["names"][0], "交付 (1).zip");
    let mut position = 0;
    for (name, bytes) in [
        ("资料.txt", b"primary".to_vec()),
        ("资料 (2).txt", b"second".to_vec()),
        ("资料 (1).txt", vec![b'Z'; 512_003]),
    ] {
        let packed =
            u32::from_le_bytes(zipped[position + 18..position + 22].try_into().unwrap()) as usize;
        let start = position + 30 + name.len();
        assert_eq!(&zipped[position + 30..start], name.as_bytes());
        let mut decoded = Vec::new();
        flate2::read::DeflateDecoder::new(&zipped[start..start + packed])
            .read_to_end(&mut decoded)
            .unwrap();
        assert_eq!(decoded.len(), bytes.len());
        assert!(decoded == bytes);
        position = start + packed;
    }
    if let Some(dir) = std::env::var_os("MORI_DESKTOP_TEST_FRAMES") {
        fs::write(PathBuf::from(dir).join("zip-fixture.zip"), zipped).unwrap();
    }
    drop(output);
    assert!(!target.exists());
    assert_eq!(fs::read(&existing).unwrap(), b"existing");
    entries[0].sha = digest(b"changed").unwrap();
    let write = |job: &Call| {
        let mut result = Output::new();
        result.write_file(&root, "交付", "zip", MAX, |dest| {
            archive(job, &entries, dest)
        })
    };
    assert_eq!(write(&job), Err(INVALID_FILE));
    job.running = Some(Arc::new(AtomicBool::new(false)));
    assert!(write(&job).is_err());
    assert!(!target.exists());
    for path in [a, b, c, existing] {
        fs::remove_file(path).unwrap();
    }
    for name in ["first", "second"] {
        fs::remove_dir(root.join(name)).unwrap();
    }
    fs::remove_dir(root).unwrap();
}
#[test]
fn shelf_batch_outputs_rollback_and_reopen() {
    use super::super::super::link::gallery;
    let _com = gallery::Apartment::new();
    let base = std::env::temp_dir().join(format!("mori-batch-{}", draft::id().unwrap()));
    let (mut profile, _) = Profile::open(base.clone()).unwrap();
    let mut job = Call::new(
        profile.book.current.clone(),
        1,
        Arc::new(AtomicBool::new(true)),
        false,
    );
    job.method = "bootstrap".into();
    job.stamp = job.clone().run(&mut profile).stamp;
    let note = base.join("文档.txt");
    fs::write(&note, "Mori 你好").unwrap();
    job.imported = vec![note.clone()];
    job.method = "drop".into();
    job.args = json!({"columnId":"temp"});
    let view = job.clone().run(&mut profile);
    let row = &view.frame.unwrap()["columns"][1]["items"][0];
    assert_eq!(row["ext"], ".txt");
    job.stamp = view.stamp;
    job.method = "processFiles".into();
    job.args = json!({"name":"打包","tool":"zip","columnId":"temp","itemIds":[row["id"]]});
    let out = base.join("shelf-files");
    let zip = out.join("打包.zip");
    let prepared = job.prepare_files(&base).unwrap();
    let data = fs::read(&zip).unwrap();
    assert_eq!(&data[..4], b"PK\x03\x04");
    let start = 30 + "文档.txt".len();
    let mut decoded = String::new();
    flate2::read::DeflateDecoder::new(&data[start..])
        .read_to_string(&mut decoded)
        .unwrap();
    assert_eq!(decoded, "Mori 你好");
    job.running = Some(Arc::new(AtomicBool::new(false)));
    let mut stale = job.clone();
    stale.prepared = Some(Ok(Arc::new(prepared)));
    assert!(stale.run(&mut profile).result.is_err());
    assert!(!zip.exists());
    job.running = None;
    job.args["tool"] = json!("qr");
    let qr = job.prepare_files(&base).unwrap();
    let id = qr.rows[0]["id"].clone();
    let mut submit = job.clone();
    submit.prepared = Some(Ok(Arc::new(qr)));
    let done = submit.run(&mut profile);
    assert_eq!(done.result.as_ref().unwrap()["highlightItemId"], id);
    job.stamp = done.stamp;
    job.args = json!({"tool":"resize","columnId":"temp","itemIds":[id],"width":64,"height":0});
    let a = job.prepare_files(&base).unwrap();
    let bytes = fs::read(text(&a.rows[0], "path")).unwrap();
    let p = gallery::decode_file(&bytes, 64).unwrap();
    assert_eq!((p.0, p.1), (64, 64));
    job.args["tool"] = json!("compress");
    job.args["kilobytes"] = json!(100);
    let b = job.prepare_files(&base).unwrap();
    let bytes = fs::read(text(&b.rows[0], "path")).unwrap();
    assert!(
        bytes.len() <= 102400
            && bytes.starts_with(&[255, 216])
            && gallery::decode_file(&bytes, 1024).is_some()
    );
    job.args["tool"] = json!("imagePdf");
    job.args["name"] = json!("图片");
    let c = job.prepare_files(&base).unwrap();
    let bytes = fs::read(text(&c.rows[0], "path")).unwrap();
    let at = bytes.windows(10).position(|s| s == b"startxref\n").unwrap() + 10;
    let pos = std::str::from_utf8(&bytes[at..])
        .unwrap()
        .lines()
        .next()
        .unwrap()
        .parse::<usize>()
        .unwrap();
    assert_eq!(&bytes[pos..pos + 4], b"xref");
    drop((a, b, c, profile));
    assert_eq!(fs::read_to_string(&note).unwrap(), "Mori 你好");
    for f in [
        "workspace.lock",
        "drop-shelf.json",
        "文档.txt",
        "shelf-files/文档 二维码.png",
    ] {
        fs::remove_file(base.join(f)).unwrap()
    }
    fs::remove_dir(out).unwrap();
    fs::remove_dir(base.join("todo")).unwrap();
    super::super::upgrade_fixture::remove_checkpoint(&base, None);
    fs::remove_dir(base).unwrap();
}
