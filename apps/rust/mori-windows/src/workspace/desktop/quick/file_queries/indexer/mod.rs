//! File indexing is exclusively demand driven. A full scan always works
//! without an index. No setup, process launches or polling at login.
mod service;
mod trusted;
use super::{scan, search, QueryResult as Result, Work};
pub use service::{setup, SETUP};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    os::windows::{ffi::OsStrExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    System::{
        Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE},
        Threading::CREATE_NO_WINDOW,
    },
    UI::Shell::{FOLDERID_LocalAppData, FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86},
};
const INSTANCE: &str = "Mori.FileSearch";
const EXE: &str = "Everything.exe";
const START: &str = "无法启动 Everything，请检查本机安装。";
const CONFIG: &str = "无法读取本地索引目录，请检查目录权限。";
const INI:&[u8]=b"[Everything]\r\nshow_tray_icon=0\r\nrun_as_admin=0\r\nrun_in_background=1\r\nauto_include_fixed_volumes=1\r\nauto_include_removable_volumes=1\r\nindex_size=1\r\nindex_date_modified=1\r\nfast_size_sort=1\r\nfast_date_modified_sort=1\r\n";

fn path16(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum State {
    Setup,
    Stopped,
    Launching(Instant),
    Indexing,
    Repair,
    Retry(&'static str),
}
impl State {
    pub fn waiting(self) -> bool {
        matches!(self, Self::Launching(_) | Self::Indexing)
    }
}
fn installed() -> Option<PathBuf> {
    let mut paths = Vec::new();
    for id in [FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86] {
        if let Some(p) = super::super::disk::system_folder(id) {
            paths.push(p.join("Everything").join(EXE))
        }
    }
    if let Some(p) = super::super::disk::system_folder(FOLDERID_LocalAppData) {
        paths.push(p.join("Programs").join("Everything").join(EXE))
    }
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        if let Ok(p) = service::registry(
            root,
            r"Software\Microsoft\Windows\CurrentVersion\App Paths\Everything.exe",
            "",
        ) {
            if let Some(v) = p.to_str() {
                paths.push(PathBuf::from(v.trim_matches('"')))
            }
        }
        if let Ok(p) = service::registry(
            root,
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Everything",
            "InstallLocation",
        ) {
            paths.push(p.join(EXE))
        }
    }
    paths.into_iter().find(|p| {
        p.file_name().is_some_and(|v| v.eq_ignore_ascii_case(EXE))
            && scan::plain_path(p)
            && p.is_file()
    })
}
fn configuration(profile: &Path) -> Result<(PathBuf, PathBuf)> {
    let dir = profile.join("file-search");
    if !scan::plain_path(profile) {
        return Err(CONFIG);
    }
    if !dir.try_exists().map_err(|_| CONFIG)? {
        fs::create_dir(&dir).map_err(|_| CONFIG)?
    }
    if !scan::plain_path(&dir) || !dir.is_dir() {
        return Err(CONFIG);
    }
    let ini = dir.join("Everything.ini");
    let db = dir.join("Everything.db");
    for path in [&ini, &db] {
        match fs::symlink_metadata(path) {
            Ok(m) if m.is_file() && scan::plain_path(path) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            _ => return Err(CONFIG),
        }
    }
    if !ini.try_exists().map_err(|_| CONFIG)? {
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&ini)
            .map_err(|_| CONFIG)?;
        file.write_all(INI).map_err(|_| CONFIG)?;
    }
    Ok((ini, db))
}
fn start(profile: &Path, work: &Work, managed: Option<(PathBuf, File)>) -> Result<State> {
    if cfg!(test) || !work.checkpoint() {
        return Err(START);
    }
    let mut command = if let Some((exe, _)) = &managed {
        let (ini, db) = configuration(profile)?;
        let mut c = Command::new(exe);
        c.args(["-instance", INSTANCE, "-config"])
            .arg(ini)
            .arg("-db")
            .arg(db);
        c
    } else {
        Command::new(installed().ok_or(START)?)
    };
    if !work.checkpoint() {
        return Err(START);
    }
    command
        .arg("-startup")
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|_| START)?;
    Ok(State::Launching(Instant::now()))
}
pub(super) fn activate(profile: &Path, work: &Work, state: State) -> Result<State> {
    if cfg!(test) || !work.checkpoint() {
        return Err(START);
    }
    if search::has_file_index() {
        return Ok(State::Indexing);
    }
    match state {
        State::Setup => {
            service::enable(work)?;
            start(profile, work, Some(service::managed()?.ok_or(START)?))
        }
        State::Stopped => start(profile, work, None),
        _ => Err(START),
    }
}
fn pending(last: Option<State>) -> Option<State> {
    match last? {
        State::Launching(at) if at.elapsed() >= Duration::from_secs(10) => {
            Some(State::Retry(START))
        }
        state @ (State::Launching(_) | State::Setup | State::Stopped | State::Repair) => {
            Some(state)
        }
        State::Indexing | State::Retry(_) => Some(State::Retry("索引连接已断开。")),
    }
}
pub(super) fn offline(profile: &Path, work: &Work, last: Option<State>) -> Result<State> {
    if let Some(state) = pending(last) {
        return Ok(state);
    }
    if cfg!(test) {
        return Ok(State::Setup);
    }
    if !work.checkpoint() {
        return Err(START);
    }
    if let Some(managed) = service::managed()? {
        return start(profile, work, Some(managed));
    }
    if installed().is_some() {
        return Ok(State::Stopped);
    }
    Ok(if service::bundled() {
        State::Setup
    } else {
        State::Repair
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn index_setup_is_explicit_and_pending_launch_has_a_deadline() {
        let work = Work::default();
        let profile = Path::new(".");
        assert_eq!(offline(profile, &work, None).unwrap(), State::Setup);
        assert!(activate(profile, &work, State::Setup).is_err());
        assert!(!State::Stopped.waiting());
        let recent = State::Launching(Instant::now());
        assert_eq!(pending(Some(recent)), Some(recent));
        assert!(matches!(
            pending(Some(State::Launching(
                Instant::now() - Duration::from_secs(12)
            ))),
            Some(State::Retry(_))
        ));
        assert!(State::Indexing.waiting());
        assert!(!pending(Some(State::Indexing)).unwrap().waiting());
    }
    #[test]
    fn managed_index_keeps_local_configuration() {
        let root =
            std::env::temp_dir().join(format!("mori-index-{}", crate::todo::draft::id().unwrap()));
        fs::create_dir(&root).unwrap();
        let (ini, db) = configuration(&root).unwrap();
        assert_eq!(fs::read(&ini).unwrap(), INI);
        assert_eq!(db, root.join("file-search/Everything.db"));
        fs::write(&ini, b"user preferences").unwrap();
        configuration(&root).unwrap();
        assert_eq!(fs::read(&ini).unwrap(), b"user preferences");
        fs::create_dir(&db).unwrap();
        assert!(configuration(&root).is_err());
        fs::remove_dir(db).unwrap();
        fs::remove_file(ini).unwrap();
        fs::remove_dir(root.join("file-search")).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
