//! Only files explicitly chosen by the user enter this layer. The managed
//! name and path are derived locally and never accepted from an import.
use super::{
    draft,
    planner::{self, Attachment},
    store::field,
};
mod export;
pub(super) use export::SaveTarget;
mod office;
#[cfg(test)]
pub(super) use office::worksheet_fixture;
mod render;
pub(super) use render::{inspect, previewable, Content};
use serde_json::{json, Value};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::Win32::Security::Cryptography::*;
pub type Result<T> = std::result::Result<T, &'static str>;
const IO: &str = "无法读取或写入文件，请检查权限和剩余空间。";
pub fn video(name: &str) -> bool {
    leaf(name)
        && name.rsplit_once('.').is_some_and(|(_, e)| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "mp4" | "mov" | "mkv" | "webm" | "avi" | "m4v" | "3gp"
            )
        })
}
pub fn photo(name: &str) -> bool {
    leaf(name)
        && name.rsplit_once('.').is_some_and(|(_, e)| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "jpg" | "jpeg" | "png" | "webp" | "heic" | "heif" | "gif" | "bmp" | "avif"
            )
        })
}
pub fn viewable(name: &str) -> bool {
    video(name)
        || photo(name)
        || leaf(name)
            && name.rsplit_once('.').is_some_and(|(_, ext)| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "txt" | "md" | "pdf" | "docx" | "xlsx" | "pptx" | "csv" | "mp3" | "wav"
                )
            })
}
#[derive(Default)]
pub struct Previews(Vec<(PathBuf, File)>);
impl Previews {
    pub fn open(&mut self, root: &Path, file: &Attachment) -> Result<PathBuf> {
        use std::os::windows::fs::OpenOptionsExt;
        if !viewable(&file.name) {
            return Err("此附件请另存后查看。");
        }
        if let Some((path, _)) = self.0.iter().find(|(path, _)| {
            path.parent()
                .and_then(|d| d.file_name())
                .and_then(|s| s.to_str())
                == Some(&file.sha)
                && path.ends_with(&file.name)
        }) {
            return Ok(path.clone());
        }
        let base = root.join("todo/preview");
        safe_dir(&base)?;
        let dir = base.join(&file.sha);
        safe_dir(&dir)?;
        let path = dir.join(&file.name);
        // Copy only after a user action. The handle denies modification so
        // an editor must save changes to another file, never to the blob.
        if path.try_exists().map_err(|_| IO)? {
            return Err("预览文件被占用，请另存后查看。");
        }
        let mut tx = Transaction::default();
        let (size, sha) = copy(
            &root.join("todo/files").join(format!("{}.blob", file.id)),
            &path,
            file.size,
            &mut tx,
        )?;
        if size != file.size || sha != file.sha {
            return Err("附件校验失败。");
        }
        let handle = OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&path)
            .map_err(|_| IO)?;
        self.0.push((path.clone(), handle));
        tx.commit();
        Ok(path)
    }
}
impl Drop for Previews {
    fn drop(&mut self) {
        for (p, handle) in self.0.drain(..) {
            drop(handle);
            if fs::remove_file(&p).is_ok() {
                if let Some(dir) = p.parent() {
                    let _ = fs::remove_dir(dir);
                }
            }
        }
    }
}
pub(crate) fn valid_shelf_name(stem: &str) -> bool {
    leaf(stem) && !reserved(stem)
}
pub(super) fn reserved(s: &str) -> bool {
    let token = s
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    matches!(
        token.as_str(),
        "CON" | "PRN" | "NUL" | "AUX" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|p| {
        token
            .strip_prefix(p)
            .is_some_and(|n| n.chars().count() == 1 && "0123456789¹²³".contains(n))
    })
}
pub fn leaf(name: &str) -> bool {
    !name.is_empty()
        && name.encode_utf16().count() <= 240
        && !name.contains(['/', '\\', ':', '*', '?', '<', '>', '|', '"'])
        && !name.ends_with([' ', '.'])
        && !name.chars().any(char::is_control)
}
pub fn attachment_paths(root: &Path, id: &str) -> [PathBuf; 2] {
    let file = root.join("todo/files").join(format!("{id}.blob"));
    let part = file.with_extension("blob.part");
    [file, part]
}
pub fn regular(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.file_attributes() & 0x400 == 0)
}
pub fn safe_dir(path: &Path) -> Result<()> {
    use std::os::windows::fs::MetadataExt;
    fs::create_dir_all(path).map_err(|_| IO)?;
    if !fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && m.file_attributes() & 0x400 == 0) {
        return Err(IO);
    }
    Ok(())
}
#[derive(Default)]
pub struct Transaction {
    pub created: Vec<PathBuf>,
    pub retired: Vec<PathBuf>,
}
impl Transaction {
    pub fn commit(&mut self) {
        self.created.clear();
        for file in self.retired.drain(..) {
            if regular(&file) {
                let _ = fs::remove_file(file);
            }
        }
    }
}
impl Drop for Transaction {
    fn drop(&mut self) {
        for p in self.created.drain(..) {
            let _ = fs::remove_file(p);
        }
    }
}
struct Hasher(BCRYPT_HASH_HANDLE);
impl Drop for Hasher {
    fn drop(&mut self) {
        unsafe {
            BCryptDestroyHash(self.0);
        }
    }
}
pub fn copy(source: &Path, to: &Path, limit: u64, tx: &mut Transaction) -> Result<(u64, String)> {
    if !regular(source) {
        return Err(IO);
    }
    let input = File::open(source).map_err(|_| IO)?;
    let size = input.metadata().map_err(|_| IO)?.len();
    copy_stream(input, size, to, limit, tx)
}
pub fn copy_stream(
    mut input: impl Read,
    size: u64,
    to: &Path,
    limit: u64,
    tx: &mut Transaction,
) -> Result<(u64, String)> {
    use std::fmt::Write as _;
    if size > limit {
        return Err("文件大小超过允许范围。");
    }
    let mut output = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(to)
        .map_err(|_| "目标文件已存在或不可写，请换一个文件名。")?;
    tx.created.push(to.to_owned());
    let mut handle = null_mut();
    if unsafe {
        BCryptCreateHash(
            BCRYPT_SHA256_ALG_HANDLE,
            &mut handle,
            null_mut(),
            0,
            null(),
            0,
            0,
        )
    } < 0
    {
        return Err(IO);
    }
    let hash = Hasher(handle);
    let mut buffer = vec![0; 131072];
    let mut read = 0;
    loop {
        let n = input.read(&mut buffer).map_err(|_| IO)?;
        if n == 0 {
            break;
        }
        read += n as u64;
        if read > size || unsafe { BCryptHashData(hash.0, buffer.as_ptr(), n as u32, 0) } < 0 {
            return Err(IO);
        }
        output.write_all(&buffer[..n]).map_err(|_| IO)?;
    }
    let mut bytes = [0u8; 32];
    if read != size || unsafe { BCryptFinishHash(hash.0, bytes.as_mut_ptr(), 32, 0) } < 0 {
        return Err(IO);
    }
    output.sync_all().map_err(|_| IO)?;
    let mut hex = String::with_capacity(64);
    for byte in bytes {
        let _ = write!(hex, "{byte:02x}");
    }
    Ok((size, hex))
}
pub fn add(
    root: &Path,
    state: &mut Value,
    parent: String,
    files: Vec<PathBuf>,
    stamp: u64,
    tx: &mut Transaction,
) -> Result<()> {
    let rows = state["rows"].as_array().ok_or(IO)?;
    if files.is_empty()
        || files.len() > 30
        || !rows.iter().any(|r| {
            r["id"] == parent
                && r["deleted"] == false
                && matches!(r["kind"].as_str(), Some("item" | "routineDay"))
        })
    {
        return Err("请选择有效待办，每次最多添加 30 个附件。");
    }
    let mut used: u64 = rows
        .iter()
        .filter(|r| r["deleted"] == false && r["kind"] == "attachment")
        .filter_map(|r| field(r, "size").as_u64())
        .sum();
    let dir = root.join("todo/files");
    safe_dir(&dir)?;
    for source in files {
        let name = source
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| leaf(s))
            .ok_or(IO)?;
        let id = draft::id().ok_or(IO)?;
        let (size, sha) = copy(
            &source,
            &dir.join(format!("{id}.blob")),
            (5u64 << 30).saturating_sub(used).min(1 << 30),
            tx,
        )?;
        used += size;
        planner::register(
            state,
            &id,
            "attachment",
            json!({"parent":parent,"name":name,"size":size,"created":planner::now(),"sha":sha}),
            stamp,
        )?;
    }
    Ok(())
}
pub fn save(root: &Path, file: Attachment, path: &SaveTarget) -> Result<()> {
    path.copy_from(
        &root.join("todo/files").join(format!("{}.blob", file.id)),
        file.size,
        |size, hash| {
            if size != file.size || hash != file.sha {
                return Err("附件校验失败，未保存文件。");
            }
            Ok(())
        },
    )?;
    Ok(())
}
