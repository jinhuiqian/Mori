//! The desktop holds a dictionary and a worker handle. Only the disposable
//! translation process opens OCR and VoxNexus model files.
mod memo;
mod terms;
mod vox;
pub(crate) use terms::lookup as local_term;
pub(crate) mod ocr;
mod online;
pub(crate) mod packages;
pub(crate) use online::{check_release, song_document, LyricQuery};
mod ort;
mod text;
pub(crate) mod worker;
use std::{
    fs::File,
    io::Read,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};
pub use text::chinese;
pub(crate) use text::{local_literal, Language};
use vox::Engine;
type Result<T> = std::result::Result<T, &'static str>;
const MODEL: &str = "本地模型无法运行，请检查模型文件。";
pub(crate) const MISSING: &str = "本地翻译需下载 VoxNexus（363 MB）";
fn verify(path: &Path, len: Option<u64>, sha: &str) -> Result<File> {
    use ring::digest::{Context, SHA256};
    packages::plain(path)?;
    let mut f = File::options()
        .read(true)
        .share_mode(1)
        .open(path)
        .map_err(|_| MISSING)?;
    let n = f.metadata().map_err(|_| MODEL)?.len();
    if n != len.unwrap_or(14186016) {
        return Err(MODEL);
    }
    let mut hash = Context::new(&SHA256);
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|_| MODEL)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n])
    }
    if hash
        .finish()
        .as_ref()
        .iter()
        .map(|v| format!("{v:02X}"))
        .collect::<String>()
        != sha
    {
        return Err(MODEL);
    }
    Ok(f)
}
fn executable() -> Result<PathBuf> {
    let p = std::env::current_exe().map_err(|_| MODEL)?;
    let dir = p.parent().ok_or(MODEL)?;
    #[cfg(test)]
    if dir.ends_with("deps") {
        return Ok(dir.parent().ok_or(MODEL)?.to_owned());
    }
    Ok(dir.to_owned())
}
