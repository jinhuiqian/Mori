//! Process identity for WASAPI. Cache successful lookups for one short
//! sampling interval and re-read the process image before every user write.
use std::{collections::HashMap, ffi::c_void, ptr::null_mut, rc::Rc};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::CloseHandle,
        Storage::FileSystem::{
            GetFileVersionInfoSizeW, GetFileVersionInfoW, QueryDosDeviceW, VerQueryValueW,
        },
        System::Threading::{
            OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
        },
    },
};

// Match the CRT casing used by the Windows session and application-key adapter.
extern "C" {
    fn towlower(c: u16) -> u16;
    fn towupper(c: u16) -> u16;
}

pub(super) struct App {
    pub path: Vec<u16>,
    pub key: Vec<u16>,
    pub label: Rc<[u16]>,
}
impl App {
    pub fn file(&self) -> &[u16] {
        filename(&self.key)
    }
}
#[derive(Default)]
pub(super) struct Processes {
    paths: HashMap<u32, Rc<App>>,
    labels: HashMap<Vec<u16>, Rc<[u16]>>,
    volumes: Vec<(Vec<u16>, [u16; 2])>,
    expires: i64,
}
impl Processes {
    pub fn advance(&mut self, now: i64) {
        if now >= self.expires {
            self.paths.clear();
            self.volumes.clear();
            self.expires = now.saturating_add(8_000_000_000);
        }
    }
    pub fn resolve_with(
        &mut self,
        pid: u32,
        fallback: impl FnOnce() -> (Option<Vec<u16>>, Option<Vec<u16>>),
    ) -> Option<Rc<App>> {
        if let Some(item) = self.paths.get(&pid) {
            return Some(Rc::clone(item));
        }
        if let Some(path) = path(pid) {
            return Some(self.remember(pid, path, None));
        }
        // Protected or elevated games may reject OpenProcess; WASAPI's own
        // session identifier still carries the NT image path.
        let (session_id, display) = fallback();
        let resolved = session_id
            .as_deref()
            .and_then(|raw| self.session_path(raw))
            .or_else(|| {
                session_id
                    .as_deref()
                    .and_then(session_token)
                    .map(|v| v.to_vec())
            });
        let path = resolved?;
        if path.is_empty() {
            return None;
        }
        Some(self.remember(pid, path, display.as_deref()))
    }
    fn remember(&mut self, pid: u32, path: Vec<u16>, display: Option<&[u16]>) -> Rc<App> {
        let key = lower(&path);
        let label = if let Some(old) = self.labels.get(&key) {
            Rc::clone(old)
        } else {
            let name = Rc::<[u16]>::from(label(&path, &key, display));
            if self.labels.len() >= 128 {
                self.labels.clear();
            }
            self.labels.insert(key.clone(), Rc::clone(&name));
            name
        };
        let item = Rc::new(App { path, key, label });
        if self.paths.len() >= 128 {
            self.paths.clear();
        }
        self.paths.insert(pid, Rc::clone(&item));
        item
    }
    fn session_path(&mut self, raw: &[u16]) -> Option<Vec<u16>> {
        let token = session_token(raw)?;
        if is_nt_device(token) {
            if self.volumes.is_empty() {
                self.volumes = dos_volumes();
            }
            if let Some(dos) = map_nt_path(token, &self.volumes) {
                return Some(dos);
            }
        }
        Some(token.to_vec())
    }
}
fn lower(path: &[u16]) -> Vec<u16> {
    path.iter().map(|&c| unsafe { towlower(c) }).collect()
}
pub(super) fn matches(pid: u32, key: &[u16]) -> bool {
    !key.is_empty() && path(pid).is_some_and(|p| lower(&p) == key)
}
pub(super) fn matches_session(pid: u32, session_id: Option<&[u16]>, key: &[u16]) -> bool {
    if key.is_empty() {
        return false;
    }
    if let Some(p) = path(pid) {
        return lower(&p) == key;
    }
    let Some(raw) = session_id else {
        return false;
    };
    let Some(token) = session_token(raw) else {
        return false;
    };
    if is_nt_device(token) {
        let volumes = dos_volumes();
        if let Some(dos) = map_nt_path(token, &volumes) {
            return lower(&dos) == key;
        }
    }
    lower(token) == key
}
fn session_token(raw: &[u16]) -> Option<&[u16]> {
    let after = raw
        .iter()
        .position(|&c| c == b'|' as u16)
        .map(|i| &raw[i + 1..])
        .unwrap_or(raw);
    let end = after
        .windows(2)
        .position(|w| w[0] == b'%' as u16 && (w[1] == b'b' as u16 || w[1] == b'B' as u16))
        .unwrap_or(after.len());
    let token = &after[..end];
    (!token.is_empty()).then_some(token)
}
fn is_nt_device(path: &[u16]) -> bool {
    const PREFIX: &[u8] = b"\\device\\";
    path.len() > PREFIX.len()
        && path[..PREFIX.len()]
            .iter()
            .zip(PREFIX)
            .all(|(&a, &b)| (a as u8).to_ascii_lowercase() == b && a < 128)
}
fn dos_volumes() -> Vec<(Vec<u16>, [u16; 2])> {
    let mut out = Vec::with_capacity(8);
    let mut buf = [0u16; 512];
    for letter in b'A'..=b'Z' {
        let drive = [letter as u16, b':' as u16, 0];
        let n = unsafe { QueryDosDeviceW(drive.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) };
        if n > 0 {
            let first = buf[..n as usize]
                .split(|&c| c == 0)
                .next()
                .unwrap_or(&[]);
            if !first.is_empty() {
                out.push((lower(first), [letter as u16, b':' as u16]));
            }
        }
    }
    out
}
fn map_nt_path(nt: &[u16], volumes: &[(Vec<u16>, [u16; 2])]) -> Option<Vec<u16>> {
    let low = lower(nt);
    for (prefix, drive) in volumes {
        if low.starts_with(prefix)
            && (low.len() == prefix.len() || nt[prefix.len()] == b'\\' as u16)
        {
            let mut dos = Vec::with_capacity(2 + nt.len() - prefix.len());
            dos.extend_from_slice(drive);
            dos.extend_from_slice(&nt[prefix.len()..]);
            return Some(dos);
        }
    }
    None
}
fn filename(path: &[u16]) -> &[u16] {
    path.rsplit(|ch| matches!(*ch, 47 | 92))
        .next()
        .unwrap_or(&[])
}
fn path(pid: u32) -> Option<Vec<u16>> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let mut value = [0u16; 4096];
    let mut length = value.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(handle, 0, value.as_mut_ptr(), &mut length) };
    unsafe {
        CloseHandle(handle);
    }
    if ok == 0 || length == 0 {
        return None;
    }
    Some(value.get(..length as usize)?.to_vec())
}

fn label(path: &[u16], key: &[u16], display: Option<&[u16]>) -> Vec<u16> {
    const KNOWN: &[(&str, &str)] = &[
        ("cloudmusic.exe", "网易云音乐"),
        ("qqmusic.exe", "QQ音乐"),
        ("kugou.exe", "酷狗音乐"),
        ("kuwomusic.exe", "酷我音乐"),
        ("spotify.exe", "Spotify"),
        ("applemusic.exe", "Apple Music"),
        ("msedge.exe", "Edge"),
        ("chrome.exe", "Chrome"),
        ("firefox.exe", "Firefox"),
        ("brave.exe", "Brave"),
        ("arc.exe", "Arc"),
        ("opera.exe", "Opera"),
        ("bilibili.exe", "哔哩哔哩"),
        ("potplayermini64.exe", "PotPlayer"),
        ("potplayermini.exe", "PotPlayer"),
        ("vlc.exe", "VLC"),
        ("wechat.exe", "微信"),
        ("weixin.exe", "微信"),
        ("qq.exe", "QQ"),
        ("discord.exe", "Discord"),
        ("steam.exe", "Steam"),
        ("obs64.exe", "OBS"),
        ("yuanshen.exe", "原神"),
        ("genshinimpact.exe", "原神"),
        ("starrail.exe", "星穹铁道"),
        ("zenlesszonezero.exe", "绝区零"),
        ("cs2.exe", "CS2"),
        ("league of legends.exe", "英雄联盟"),
        ("valorant-win64-shipping.exe", "无畏契约"),
    ];
    let base = filename(key);
    for &(exe, name) in KNOWN {
        if base.iter().copied().eq(exe.encode_utf16()) {
            return name.encode_utf16().collect();
        }
    }
    if let Some(name) = file_description(path).filter(|s| !s.is_empty() && s.len() <= 48) {
        return name;
    }
    if let Some(raw) = display {
        let cleaned = super::super::identity::clean(raw);
        if !cleaned.is_empty() && cleaned[0] != b'@' as u16 && cleaned.len() <= 48 {
            return cleaned;
        }
    }
    let base = filename(path);
    let len = base.iter().rposition(|&ch| ch == 46).unwrap_or(base.len());
    let mut stem = base[..len].to_vec();
    if let Some(first) = stem.first_mut() {
        *first = unsafe { towupper(*first) };
    }
    stem
}

pub fn file_description(path: &[u16]) -> Option<Vec<u16>> {
    version_field(path, &["FileDescription", "ProductName"])
}
pub fn original_filename(path: &[u16]) -> Option<Vec<u16>> {
    version_field(path, &["OriginalFilename"])
}
fn version_field(path: &[u16], fields: &[&str]) -> Option<Vec<u16>> {
    let mut path = path.to_vec();
    path.push(0);
    let mut handle = 0;
    let len = unsafe { GetFileVersionInfoSizeW(path.as_ptr(), &mut handle) };
    if len == 0 || len >= 1024 * 1024 {
        return None;
    }
    let mut block = vec![0u8; len as usize];
    if unsafe { GetFileVersionInfoW(path.as_ptr(), 0, len, block.as_mut_ptr().cast()) } == 0 {
        return None;
    }
    let query = |key: *const u16, width: usize| -> Option<&[u8]> {
        let mut ptr: *mut c_void = null_mut();
        let mut len = 0;
        if unsafe { VerQueryValueW(block.as_ptr().cast(), key, &mut ptr, &mut len) } == 0
            || ptr.is_null()
        {
            return None;
        }
        let off = (ptr as usize).checked_sub(block.as_ptr() as usize)?;
        let total = (len as usize).checked_mul(width)?;
        block.get(off..off.checked_add(total)?)
    };
    let translation = query(w!(r"\VarFileInfo\Translation"), 1)
        .and_then(|v| v.get(..4))
        .map(|v| {
            (
                u16::from_le_bytes([v[0], v[1]]),
                u16::from_le_bytes([v[2], v[3]]),
            )
        });
    for (lang, page) in translation.into_iter().chain([(0x0409, 0x04b0)]) {
        for field in fields {
            let name = format!(r"\StringFileInfo\{lang:04x}{page:04x}\{field}");
            let key: Vec<_> = name.encode_utf16().chain([0]).collect();
            if let Some(bytes) = query(key.as_ptr(), 2) {
                let raw: Vec<_> = bytes
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .take_while(|&ch| ch != 0)
                    .collect();
                let text = super::super::identity::clean(&raw);
                if !text.is_empty() {
                    return Some(text);
                }
            }
        }
    }
    None
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn player_names_and_keys_are_stable() {
        let path: Vec<_> = r"C:\Fixture\CloudMusic.exe".encode_utf16().collect();
        let key = lower(&path);
        assert_eq!(String::from_utf16_lossy(filename(&key)), "cloudmusic.exe");
        assert_eq!(
            String::from_utf16_lossy(&label(&path, &key, None)),
            "网易云音乐"
        );
    }
    #[test]
    fn session_identifier_maps_nt_game_paths_and_respects_volume_boundaries() {
        let raw: Vec<_> = r"{0.0.0.00000000}.{abc}|\Device\HarddiskVolume10\Games\VALORANT-Win64-Shipping.exe%b{0000}"
            .encode_utf16()
            .collect();
        let token = session_token(&raw).unwrap();
        let volumes = vec![
            (
                lower(&r"\Device\HarddiskVolume1".encode_utf16().collect::<Vec<_>>()),
                [b'C' as u16, b':' as u16],
            ),
            (
                lower(&r"\Device\HarddiskVolume10".encode_utf16().collect::<Vec<_>>()),
                [b'D' as u16, b':' as u16],
            ),
        ];
        let mapped = map_nt_path(token, &volumes).unwrap();
        assert_eq!(
            String::from_utf16_lossy(&mapped),
            r"D:\Games\VALORANT-Win64-Shipping.exe"
        );
        let key = lower(&mapped);
        assert_eq!(
            String::from_utf16_lossy(&label(&mapped, &key, None)),
            "无畏契约"
        );
        let display: Vec<_> = "My Indie Game".encode_utf16().collect();
        let custom: Vec<_> = r"D:\Games\game_bin.exe".encode_utf16().collect();
        let custom_key = lower(&custom);
        assert_eq!(
            String::from_utf16_lossy(&label(&custom, &custom_key, Some(&display))),
            "My Indie Game"
        );
        let indirect: Vec<_> = "@%SystemRoot%\\System32\\AudioSrv.Dll,-202"
            .encode_utf16()
            .collect();
        assert_eq!(
            String::from_utf16_lossy(&label(&custom, &custom_key, Some(&indirect))),
            "Game_bin"
        );
    }
}
