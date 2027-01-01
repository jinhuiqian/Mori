//! The launcher UI only sees opaque IDs. The profile worker accepts destinations
//! discovered by this process, never a target sent in a UI message.
use super::{words, Layout};
use crate::data::wide;
use crate::workspace::desktop::{disk, documents};
use ring::digest::{digest, SHA256};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows::{
    core::{Interface, HSTRING},
    Win32::{
        System::Com::{
            CoCreateInstance, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ,
        },
        UI::Shell::*,
    },
};
use windows_sys::Win32::System::Registry::*;
const PREFIX: &str = r"shell:AppsFolder\";
#[derive(PartialEq)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub keywords: String,
    pub kind: &'static str,
}
#[derive(Default, PartialEq)]
pub struct Directory {
    pub entries: BTreeMap<String, Entry>,
    pub aliases: HashMap<String, String>,
}
impl Directory {
    pub fn canonical<'a>(&'a self, id: &'a str) -> &'a str {
        if id == "command:messages" {
            return "command:devices";
        }
        self.aliases.get(id).map(String::as_str).unwrap_or(id)
    }
    pub(super) fn align(&self, layout: &mut Layout) {
        let retired = |id: &str| matches!(id, "command:fileSearch" | "command:diskSpace");
        for (list, max) in [
            (&mut layout.pinned, 180),
            (&mut layout.recent, 90),
            (&mut layout.hidden, 10000),
        ] {
            let mut seen = HashSet::new();
            list.retain_mut(|v| {
                let id = self.canonical(v);
                if retired(id) {
                    return false;
                }
                if id != v {
                    *v = id.to_string()
                }
                seen.insert(v.clone())
            });
            list.truncate(max);
        }
        for stats in std::iter::once(&mut layout.usage).chain(layout.query_usage.values_mut()) {
            let original = std::mem::take(stats);
            for (id, record) in original {
                if retired(&id) {
                    continue;
                }
                let merged = stats.entry(self.canonical(&id).to_owned()).or_default();
                merged.count = merged.count.saturating_add(record.count).min(1_000_000);
                merged.last_used_at = merged.last_used_at.max(record.last_used_at);
            }
        }
    }
}
fn ids(path: &str) -> (String, String) {
    let hash = digest(&SHA256, path.to_uppercase().as_bytes());
    let mut key = String::from("app:");
    for b in hash.as_ref() {
        use std::fmt::Write;
        let _ = write!(key, "{b:02X}");
    }
    let old = digest(&SHA256, path.to_lowercase().as_bytes());
    (
        key,
        format!(
            "app:{:032x}",
            u128::from_le_bytes(old.as_ref()[..16].try_into().unwrap())
        ),
    )
}

fn shell_identity(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 512
        && !id.starts_with(['.', '-'])
        && id
            .chars()
            .all(|c| c.is_alphanumeric() || "._-!{} ".contains(c))
}
pub(in super::super) fn executable(p: &Path) -> bool {
    if let Some(s) = p.to_str() {
        if let Some(id) = s.strip_prefix(PREFIX) {
            return shell_identity(id);
        }
        if words::SETTINGS.iter().any(|row| row.3 == s) {
            return true;
        }
    }
    p.extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("exe") || s.eq_ignore_ascii_case("lnk"))
        && disk::scan::plain_path(p)
        && documents::regular(p)
}
fn eligible(name: &str, target: &Path, args: &str) -> bool {
    let label = name.to_lowercase();
    if name.is_empty()
        || name.encode_utf16().count() > 200
        || name.chars().any(char::is_control)
        || [
            "卸载",
            "帮助",
            "说明文档",
            "使用手册",
            "安装中心",
            "官方网站",
            "开发者命令",
            "内存诊断",
            "developer command prompt",
            "developer powershell",
            "release notes",
            "support center",
            "installation center",
            "memory diagnos",
            "troubleshooter",
            "application verifier",
            "windows software development kit",
            "mysql command line",
            "python 3",
            "node.js",
        ]
        .iter()
        .any(|s| label.contains(s))
        || label.split(|c: char| !c.is_alphanumeric()).any(|s| {
            s.starts_with("uninstall")
                || matches!(
                    s,
                    "documentation"
                        | "manual"
                        | "manuals"
                        | "readme"
                        | "website"
                        | "help"
                        | "installer"
                        | "debuggable"
                        | "idle"
                )
        })
    {
        return false;
    }
    let args = args.to_lowercase();
    if args
        .split_whitespace()
        .any(|s| matches!(s, "-uninstall" | "--uninstall" | "/uninstall"))
        || (args.contains("http://") || args.contains("https://")) && !args.contains("--app-id=")
    {
        return false;
    }
    if let Some(id) = target.to_str().and_then(|s| s.strip_prefix(PREFIX)) {
        return shell_identity(id);
    }
    if !target.is_absolute()
        || !target
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("exe"))
    {
        return false;
    }
    let file = target
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    match file.as_str() {
        "cmd.exe" | "powershell.exe" | "pwsh.exe" | "taskmgr.exe" => false, // fixed system entries below
        "update.exe" | "updater.exe" => args.contains("--processstart"),
        "setup.exe" | "install.exe" | "python.exe" | "py.exe" | "node.exe" | "mysql.exe"
        | "mysqld.exe" | "mmc.exe" | "mdsched.exe" | "charmap.exe" | "dcomcnfg.exe"
        | "odbcad32.exe" | "perfmon.exe" | "msconfig.exe" | "msinfo32.exe" | "resmon.exe"
        | "appverif.exe" | "appcertui.exe" | "powershell_ise.exe" => false,
        _ => !file.starts_with("unins") && !file.starts_with("python"),
    }
}

#[derive(Default)]
struct Build {
    output: Directory,
    names: HashMap<String, String>,
    targets: HashMap<(String, String), String>,
    icu: Option<words::Pinyin>,
}
impl Build {
    fn add(&mut self, label: &str, path: PathBuf, resolved: &Path, args: &str) {
        let name = label.trim();
        if !eligible(name, resolved, args) || self.output.entries.len() >= 10000 {
            return;
        }
        let Some(raw) = path.to_str() else { return };
        let (id, old) = ids(raw);
        let name_key = name.to_lowercase();
        let target = (resolved.to_string_lossy().to_uppercase(), args.to_string());
        let found = self
            .names
            .get(&name_key)
            .or_else(|| self.targets.get(&target))
            .cloned();
        let canonical = found.unwrap_or_else(|| id.clone());
        self.names
            .entry(name_key)
            .or_insert_with(|| canonical.clone());
        self.targets
            .entry(target)
            .or_insert_with(|| canonical.clone());
        self.output.aliases.insert(old, canonical.clone());
        if canonical != id {
            self.output.aliases.insert(id, canonical.clone());
            if let Some(existing) = self.output.entries.get_mut(&canonical) {
                if !name.eq_ignore_ascii_case(&existing.name) {
                    existing.keywords.push(' ');
                    existing.keywords.push_str(name);
                }
            }
            return;
        }
        let mut keywords = words::keywords(name, self.icu.as_ref());
        if let Some(file) = resolved
            .file_name()
            .and_then(|v| v.to_str())
            .filter(|v| v.to_ascii_lowercase().ends_with(".exe"))
        {
            keywords.push(' ');
            keywords.push_str(file);
        }
        self.output.entries.insert(
            id,
            Entry {
                path,
                name: name.to_string(),
                keywords,
                kind: "app",
            },
        );
    }
    unsafe fn shell(&mut self) {
        let Ok(folder): windows::core::Result<IShellItem> =
            SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)
        else {
            return;
        };
        let Ok(items): windows::core::Result<IEnumShellItems> =
            folder.BindToHandler(None, &BHID_EnumItems)
        else {
            return;
        };
        for _ in 0..2000 {
            let mut batch = [None];
            if items.Next(&mut batch, None).is_err() {
                break;
            }
            let Some(item) = batch[0].take() else { break };
            let get = |tag| {
                let p = item.GetDisplayName(tag).ok()?;
                let s = p.to_string().ok();
                CoTaskMemFree(Some(p.0.cast()));
                s
            };
            let (Some(label), Some(id)) =
                (get(SIGDN_NORMALDISPLAY), get(SIGDN_PARENTRELATIVEPARSING))
            else {
                continue;
            };
            let path = if shell_identity(&id) {
                PathBuf::from(format!("{PREFIX}{id}"))
            } else {
                PathBuf::from(id)
            };
            if !executable(&path) {
                continue;
            }
            if path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("lnk"))
            {
                self.shortcut(&path, &label)
            } else {
                self.add(&label, path.clone(), &path, "")
            }
        }
    }
    fn shortcut(&mut self, path: &Path, name: &str) {
        if !executable(path) {
            return;
        }
        let read = || unsafe {
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
            let file: IPersistFile = link.cast().ok()?;
            file.Load(&HSTRING::from(path.as_os_str()), STGM_READ)
                .ok()?;
            let mut raw = vec![0; 32768];
            link.GetPath(&mut raw, null_mut(), SLGP_RAWPATH.0 as u32)
                .ok()?;
            let target =
                expand(&String::from_utf16(&raw[..raw.iter().position(|v| *v == 0)?]).ok()?)?;
            raw[0] = 0;
            link.GetArguments(&mut raw).ok()?;
            Some((
                target,
                String::from_utf16(&raw[..raw.iter().position(|v| *v == 0)?]).ok()?,
            ))
        };
        if let Some((resolved, args)) = read() {
            if executable(&resolved) {
                self.add(name, path.to_owned(), &resolved, &args)
            }
        }
    }
    fn shortcuts(&mut self, dir: &Path, depth: usize, budget: &mut usize) {
        if depth > 8 || *budget == 0 || !disk::scan::plain_path(dir) {
            return;
        }
        let Ok(files) = std::fs::read_dir(dir) else {
            return;
        };
        for e in files.flatten() {
            if *budget == 0 {
                break;
            }
            let Ok(ty) = e.file_type() else { continue };
            let path = e.path();
            if ty.is_dir() && !e.file_name().eq_ignore_ascii_case("Administrative Tools") {
                self.shortcuts(&path, depth + 1, budget);
            } else if ty.is_file()
                && path
                    .extension()
                    .is_some_and(|v| v.eq_ignore_ascii_case("lnk"))
            {
                *budget -= 1;
                if let Some(name) = path.file_stem().and_then(|s| s.to_str()) {
                    self.shortcut(&path, name)
                }
            }
        }
    }

    fn registered(&mut self) {
        let key = wide(r"Software\Microsoft\Windows\CurrentVersion\App Paths");
        for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
            for view in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
                unsafe {
                    let mut hive = null_mut();
                    if RegOpenKeyExW(root, key.as_ptr(), 0, KEY_READ | view, &mut hive) != 0 {
                        continue;
                    }
                    for i in 0..2000 {
                        let mut name = [0u16; 512];
                        let mut len = name.len() as u32;
                        if RegEnumKeyExW(
                            hive,
                            i,
                            name.as_mut_ptr(),
                            &mut len,
                            null_mut(),
                            null_mut(),
                            null_mut(),
                            null_mut(),
                        ) != 0
                        {
                            break;
                        }
                        let mut path = [0u16; 4096];
                        let mut bytes = std::mem::size_of_val(&path) as u32;
                        if RegGetValueW(
                            hive,
                            name.as_ptr(),
                            null(),
                            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
                            null_mut(),
                            path.as_mut_ptr().cast(),
                            &mut bytes,
                        ) != 0
                        {
                            continue;
                        }
                        let Ok(raw) = String::from_utf16(&path[..bytes as usize / 2]) else {
                            continue;
                        };
                        let raw = raw.trim_end_matches('\0').trim();
                        let path = PathBuf::from(
                            raw.strip_prefix('"')
                                .and_then(|s| s.strip_suffix('"'))
                                .unwrap_or(raw),
                        );
                        if !path
                            .extension()
                            .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
                            || !executable(&path)
                        {
                            continue;
                        }
                        let key = (path.to_string_lossy().to_uppercase(), String::new());
                        if let Some(to) = self.targets.get(&key) {
                            let id = ids(&key.0).0;
                            if *to != id {
                                self.output.aliases.insert(id, to.clone());
                            }
                            continue;
                        }
                        let words = path.as_os_str().encode_wide().collect::<Vec<_>>();
                        let Some(label) = mori_island::file_description(&words)
                            .and_then(|v| String::from_utf16(&v).ok())
                            .filter(|s| !s.is_empty() && s.len() <= 600)
                            .or_else(|| path.file_stem()?.to_str().map(String::from))
                        else {
                            continue;
                        };
                        self.add(&label, path.clone(), &path, "")
                    }
                    RegCloseKey(hive);
                }
            }
        }
    }
    fn system(&mut self) {
        for &(id, name, keys, uri) in words::SETTINGS {
            self.output.entries.insert(
                id.into(),
                Entry {
                    path: uri.into(),
                    name: name.into(),
                    keywords: keys.into(),
                    kind: "setting",
                },
            );
        }
        if let Some(sys) = disk::system_folder(windows_sys::Win32::UI::Shell::FOLDERID_System) {
            for (id, name, keywords, file) in [
                (
                    "cmd",
                    "CMD",
                    "命令提示符 命令行 mingling ml command prompt",
                    "cmd.exe",
                ),
                (
                    "powershell",
                    "PowerShell",
                    "Windows PowerShell 终端 脚本 ps",
                    r"WindowsPowerShell\v1.0\powershell.exe",
                ),
                (
                    "taskmanager",
                    "任务管理器",
                    "renwuguanliqi rwglq task manager taskmgr 进程",
                    "Taskmgr.exe",
                ),
            ] {
                let path = sys.join(file);
                if !executable(&path) {
                    continue;
                }
                let key = format!("system:{id}");
                self.output.entries.retain(|old, e| {
                    if e.name.eq_ignore_ascii_case(name) {
                        self.output.aliases.insert(old.clone(), key.clone());
                        return false;
                    }
                    true
                });
                self.output.entries.insert(
                    key,
                    Entry {
                        path,
                        name: name.into(),
                        keywords: keywords.into(),
                        kind: "tool",
                    },
                );
            }
        }
    }
}
fn expand(raw: &str) -> Option<PathBuf> {
    let mut text = String::new();
    let mut parts = raw.split('%');
    text.push_str(parts.next()?);
    while let Some(var) = parts.next() {
        text.push_str(&std::env::var(var).ok()?);
        text.push_str(parts.next()?);
    }
    Some(text.into())
}
pub fn discover() -> Directory {
    if cfg!(test) {
        return Directory::default();
    }
    let _com = super::link::gallery::Apartment::new();
    let mut b = Build {
        icu: words::Pinyin::new(),
        ..Build::default()
    };
    unsafe { b.shell() }
    for id in [
        windows_sys::Win32::UI::Shell::FOLDERID_StartMenu,
        windows_sys::Win32::UI::Shell::FOLDERID_CommonStartMenu,
        windows_sys::Win32::UI::Shell::FOLDERID_Desktop,
        windows_sys::Win32::UI::Shell::FOLDERID_PublicDesktop,
    ] {
        if let Some(p) = disk::system_folder(id) {
            b.shortcuts(&p, 0, &mut 2000)
        }
    }
    b.registered();
    b.system();
    b.output
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalog_links_packaged_apps_and_old_pins_without_duplicating_results() {
        let mut b = Build::default();
        let app = Path::new(r"shell:AppsFolder\Sample.Tools_123!App");
        let path = Path::new(r"C:\Programs\示例.exe");
        let lnk = r"C:\Menu\示例.lnk";
        b.add("示例", app.into(), app, "");
        b.add("示例", lnk.into(), path, "");
        b.add("另一个名称", path.into(), path, "");
        b.add(
            "另一个模式",
            r"C:\Menu\模式.lnk".into(),
            path,
            "-profile office",
        );
        b.add("帮助", r"C:\Menu\帮助.lnk".into(), path, "");
        b.add("remove", r"C:\Menu\remove.lnk".into(), path, "--uninstall");
        assert_eq!(b.output.entries.len(), 2);
        let key = ids(app.to_str().unwrap()).0;
        let (alias, native) = ids(lnk);
        assert_eq!(key.len(), 68);
        assert_eq!(b.output.canonical(&ids(path.to_str().unwrap()).0), key);
        let mut layout = Layout {
            pinned: vec![alias, native, key.clone()],
            ..Layout::default()
        };
        b.output.align(&mut layout);
        assert_eq!(layout.pinned, vec![key]);
        assert!(executable(app));
        assert!(executable(Path::new("ms-settings:bluetooth")));
        for wrong in [
            r"shell:AppsFolder\..\other",
            "ms-settings:unknown",
            r"shell:AppsFolder\https://example.org",
            r"\\host\apps\start.exe",
        ] {
            assert!(!executable(Path::new(wrong)));
        }
    }
}
