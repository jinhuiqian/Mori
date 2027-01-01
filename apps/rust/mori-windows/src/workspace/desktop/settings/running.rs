//! Changes come only from explicit controls on the settings page.
//! A stale registry value belonging to another installation is never removed.
use super::super::{files::Hub, store};
use std::path::{Path, PathBuf};
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Run {
    pub screen: ScreenKeys,
    pub editor: super::EditorStyles,
    pub input: Bindings,
    pub launch: Option<bool>,
    pub tray: bool,
    pub wallpaper: mori_island::panel::BackgroundSetting,
    pub panel_light: Option<(u128, u8)>,
    pub codex: bool,
    pub otp_sound: bool,
}
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Shortcut {
    #[default]
    DoubleCtrl,
    AltSpace,
    CtrlSpace,
    None,
}
impl Shortcut {
    pub const ALL: [Self; 4] = [
        Self::DoubleCtrl,
        Self::AltSpace,
        Self::CtrlSpace,
        Self::None,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::DoubleCtrl => "双击 Ctrl",
            Self::AltSpace => "Alt + Space",
            Self::CtrlSpace => "Ctrl + Space",
            Self::None => "关闭",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Bindings {
    pub shortcut: Shortcut,
    pub selection: bool,
}
impl Default for Bindings {
    fn default() -> Self {
        Self {
            shortcut: Shortcut::DoubleCtrl,
            selection: true,
        }
    }
}
impl Bindings {
    fn load(base: &Path) -> Self {
        let disabled = Self {
            shortcut: Shortcut::None,
            selection: false,
        };
        match store::bounded(&base.join("input.json"), 1024) {
            Ok(buf) => serde_json::from_slice(&buf).unwrap_or(disabled),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(_) => disabled,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "Vec<(u16,u16)>")]
pub struct ScreenKeys(pub [(u16, u16); 3]);
impl TryFrom<Vec<(u16, u16)>> for ScreenKeys {
    type Error = &'static str;
    fn try_from(keys: Vec<(u16, u16)>) -> Result<Self, Self::Error> {
        match keys.as_slice() {
            [capture, pin] => Ok(Self::legacy([*capture, *pin])),
            [capture, pin, reopen] => Ok(Self([*capture, *pin, *reopen])),
            _ => Err("invalid capture shortcuts"),
        }
    }
}
impl Default for ScreenKeys {
    fn default() -> Self {
        Self([(112, 0), (114, 0), (115, 0)])
    }
}
impl ScreenKeys {
    pub fn legacy(pair: [(u16, u16); 2]) -> Self {
        let reopen = Self::default().0[2];
        // Never overwrite a user's existing F4 or silently take a different key.
        Self([
            pair[0],
            pair[1],
            if pair.contains(&reopen) {
                (0, 0)
            } else {
                reopen
            },
        ])
    }
    pub fn valid(&self) -> bool {
        self.0.iter().enumerate().all(|(i, &(k, m))| {
            (i == 2 && (k, m) == (0, 0))
                || (!self.0[..i].contains(&(k, m))
                    && crate::capture::geometry::mori_capture_valid_key(k as i32, m as i32))
        })
    }
    pub fn modifiers(m: u16) -> String {
        let mut s = String::new();
        for (mask, label) in [(2, "Ctrl + "), (1, "Alt + "), (4, "Shift + ")] {
            if m & mask != 0 {
                s.push_str(label)
            }
        }
        s
    }
    pub fn name(&self, at: usize) -> String {
        let (key, m) = self.0[at];
        if key == 0 {
            return "未设置".into();
        }
        let mut s = Self::modifiers(m);
        s.push_str(&match key {
            112..=122 => format!("F{}", key - 111),
            44 => "PrtSc".to_string(),
            k => (k as u8 as char).to_string(),
        });
        s
    }
}
#[test]
fn legacy_capture_keys_preserve_user_f4_and_round_trip() {
    let regular: ScreenKeys = serde_json::from_str("[[112,0],[114,0]]").unwrap();
    assert_eq!(regular, ScreenKeys::default());
    let old: ScreenKeys = serde_json::from_str("[[115,0],[114,0]]").unwrap();
    assert!(old.valid());
    assert_eq!(old.name(0), "F4");
    assert_eq!(old.name(2), "未设置");
    assert_eq!(
        serde_json::from_slice::<ScreenKeys>(&serde_json::to_vec(&old).unwrap()).unwrap(),
        old
    );
    assert!(!ScreenKeys([(115, 0), (114, 0), (115, 0)]).valid());
}
pub enum Change {
    Screen(ScreenKeys),
    Input(Bindings),
    Login(bool),
    Background(bool),
    Wallpaper(u8, Option<PathBuf>),
    SelectPicture(u128),
    RemovePicture(u128),
    PictureLight(u128, u8),
    Codex(bool),
    Sound(bool),
    Inbox(Option<PathBuf>),
}
const FAILURE: &str = "无法更新 Windows 启动项。";
const WRITE: &str = "设置未保存，请重试。";
fn command(exe: &Path) -> Option<String> {
    let text = exe.to_str()?;
    if !exe.is_absolute() || text.contains(['"', '\r', '\n']) {
        return None;
    }
    let line = format!("\"{text}\" --background");
    (line.encode_utf16().count() < 260).then_some(line)
}
fn owned(current: Option<&[u16]>, expected: &str) -> Option<bool> {
    let Some(value) = current else {
        return Some(false);
    };
    let line = String::from_utf16(value.strip_suffix(&[0])?).ok()?;
    line.eq_ignore_ascii_case(expected).then_some(true)
}
#[cfg(not(test))]
fn registration(update: Option<bool>) -> Option<bool> {
    use crate::data::wide;
    use std::ptr::null_mut;
    use windows_sys::Win32::{Foundation::*, System::Registry::*};
    let cmd = command(&std::env::current_exe().ok()?)?;
    let sub = wide(r"Software\Microsoft\Windows\CurrentVersion\Run");
    let name = wide("Mori.Native");
    let query = || unsafe {
        let mut data = [0u16; 300];
        let mut len = std::mem::size_of_val(&data) as u32;
        match RegGetValueW(
            HKEY_CURRENT_USER,
            sub.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            data.as_mut_ptr().cast(),
            &mut len,
        ) {
            ERROR_FILE_NOT_FOUND => owned(None, &cmd),
            ERROR_SUCCESS if len % 2 == 0 => owned(Some(data.get(..len as usize / 2)?), &cmd),
            _ => None,
        }
    };
    let present = query()?;
    let Some(enable) = update.filter(|v| *v != present) else {
        return Some(present);
    };
    unsafe {
        let status = if enable {
            let value = wide(&cmd);
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                sub.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                value.as_ptr().cast(),
                (value.len() * 2) as u32,
            )
        } else {
            let mut key = null_mut();
            if RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_SET_VALUE, &mut key)
                != ERROR_SUCCESS
            {
                return None;
            }
            let result = if query() == Some(true) {
                RegDeleteValueW(key, name.as_ptr())
            } else {
                ERROR_ACCESS_DENIED
            };
            RegCloseKey(key);
            result
        };
        if status != ERROR_SUCCESS {
            return None;
        }
    }
    query().filter(|v| *v == enable)
}
#[cfg(test)]
fn registration(update: Option<bool>) -> Option<bool> {
    thread_local! {static SIMULATED:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};}
    SIMULATED.with(|cell| {
        if let Some(v) = update {
            cell.set(v)
        }
        Some(cell.get())
    })
}
pub(super) fn preferences(base: &Path) -> Result<serde_json::Value, &'static str> {
    use serde_json::{json, Value};
    let value: Value = match store::bounded(&base.join("preferences.json"), 1 << 20) {
        Ok(data) => serde_json::from_slice(data.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&data))
            .map_err(|_| WRITE)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
        _ => return Err(WRITE),
    };
    if !value.is_object()
        || !matches!(value["WindowsCodexEnabled"], Value::Null | Value::Bool(_))
        || value.get("OtpSound").is_some_and(|v| !v.is_boolean())
    {
        return Err("设置暂时无法读取，已保留原配置。");
    }
    Ok(value)
}
fn save_switch(base: &Path, name: &str, on: bool) -> Result<(), &'static str> {
    let mut prefs = preferences(base)?;
    prefs[name] = on.into();
    save_preferences(base, &prefs)
}
pub(super) fn save_preferences(base: &Path, prefs: &serde_json::Value) -> Result<(), &'static str> {
    let bytes = serde_json::to_vec(prefs).map_err(|_| WRITE)?;
    if bytes.len() > 1 << 20 {
        return Err(WRITE);
    }
    store::atomic(&base.join("preferences.json"), &bytes).map_err(|_| WRITE)
}
impl Run {
    pub(in super::super) fn picture_identity(
        &self,
    ) -> Option<(mori_island::panel::BackgroundSetting, u128)> {
        self.panel_light.map(|(id, _)| (self.wallpaper, id))
    }
    pub fn load(base: &Path) -> Self {
        Self::load_with_picture(base, None)
    }
    fn load_with_picture(base: &Path, known: Option<u128>) -> Self {
        let prefs = preferences(base).unwrap_or_default();
        let tray = match store::bounded(&base.join("closeToTray"), 8) {
            Ok(v) => v == b"true",
            Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        };
        let wallpaper = mori_island::panel::BackgroundSetting::read(base);
        Self {
            tray,
            wallpaper,
            panel_light: if wallpaper.kind == 3 {
                super::wallpaper::light(base, known)
            } else {
                None
            },
            editor: super::EditorStyles::read(&prefs).unwrap_or_default(),
            codex: prefs["WindowsCodexEnabled"] == true,
            otp_sound: prefs["OtpSound"] != false,
            input: Bindings::load(base),
            screen: store::bounded(&base.join("captureKeys.json"), 512)
                .ok()
                .and_then(|s| serde_json::from_slice::<ScreenKeys>(&s).ok())
                .filter(|v| v.valid())
                .unwrap_or_default(),
            launch: registration(None),
        }
    }
    pub(in super::super) fn change(
        base: &Path,
        hub: &Hub,
        change: Change,
        cached: Option<(mori_island::panel::BackgroundSetting, u128)>,
    ) -> Result<(Self, Option<super::wallpaper::Update>), &'static str> {
        let mut update = None;
        let picture = cached
            .filter(|(stamp, _)| *stamp == mori_island::panel::BackgroundSetting::read(base))
            .map(|(_, id)| id);
        match change {
            Change::Codex(on) => save_switch(base, "WindowsCodexEnabled", on)?,
            Change::Sound(on) => save_switch(base, "OtpSound", on)?,
            Change::Screen(keys) => {
                if !keys.valid() {
                    return Err("两个快捷键不能相同。");
                }
                store::atomic(
                    &base.join("captureKeys.json"),
                    &serde_json::to_vec(&keys).map_err(|_| WRITE)?,
                )
                .map_err(|_| WRITE)?
            }
            Change::Input(mode) => store::atomic(
                &base.join("input.json"),
                &serde_json::to_vec(&mode).map_err(|_| WRITE)?,
            )
            .map_err(|_| WRITE)?,
            Change::Wallpaper(kind, path) => {
                update = super::wallpaper::save(base, kind, path.as_deref())?;
            }
            Change::SelectPicture(id) => update = Some(super::wallpaper::select(base, id)?),
            Change::RemovePicture(id) => update = Some(super::wallpaper::remove(base, id)?),
            Change::PictureLight(id, value) => {
                if picture != Some(id) {
                    return Err("背景已经更换，请重新选择图片。");
                }
                super::wallpaper::save_light(base, id, value)?;
            }
            Change::Background(on) => store::atomic(
                &base.join("closeToTray"),
                if on { b"true" } else { b"false" },
            )
            .map_err(|_| WRITE)?,
            Change::Login(on) => {
                registration(Some(on)).ok_or(FAILURE)?;
            }
            Change::Inbox(path) => hub.set_inbox(path)?,
        }
        let id = update
            .as_ref()
            .and_then(super::wallpaper::Update::selected)
            .or(picture);
        Ok((Self::load_with_picture(base, id), update))
    }
}
#[cfg(test)]
#[test]
fn broken_preferences_are_not_overwritten() {
    let root = std::env::temp_dir().join(format!(
        "mori-notifications-{}",
        crate::todo::draft::id().unwrap()
    ));
    std::fs::create_dir(&root).unwrap();
    let path = root.join("preferences.json");
    for bad in [b"not-json".as_slice(), br#"{"WindowsCodexEnabled":"true"}"#] {
        std::fs::write(&path, bad).unwrap();
        assert!(!Run::load(&root).codex);
        assert!(save_switch(&root, "WindowsCodexEnabled", true).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), bad);
    }
    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(root).unwrap();
}
#[test]
fn protects_unrelated_startup_entries() {
    let cmd = command(Path::new(r"C:\Mori start\mori.exe")).unwrap();
    let w = crate::data::wide;
    assert_eq!(cmd, r#""C:\Mori start\mori.exe" --background"#);
    assert_eq!(owned(None, &cmd), Some(false));
    assert_eq!(owned(Some(&w(&cmd)), &cmd), Some(true));
    assert_eq!(owned(Some(&w(&(cmd.clone() + " --other"))), &cmd), None);
    assert_eq!(owned(Some(&w(r"C:\other\mori.exe")), &cmd), None);
    assert!(command(Path::new("mori.exe")).is_none());
}
